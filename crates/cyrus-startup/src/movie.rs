//! Shared installed Smacker playback. Rules live in preservation's engine/movies.md.
use super::StartupContent;
use super::menu::MenuState;
use super::menu::MovieRequest;
use super::menu::MovieStatus;
#[cfg(not(target_arch = "wasm32"))]
use super::movie_native::StreamingAudio;
#[cfg(not(target_arch = "wasm32"))]
use bevy::audio::{AddAudioSource, AudioPlayer, AudioSink, PlaybackSettings};
use bevy::prelude::*;
use cyrus_assets::movie::{MovieDefinition, Prepared};
use cyrus_game::AppState;
#[cfg(not(target_arch = "wasm32"))]
use cyrus_media::Packets;
use std::{sync::Mutex, time::Duration};
#[cfg(target_arch = "wasm32")]
pub(super) const BROWSER_DECODE_BUDGET: Duration = Duration::from_millis(8);
#[cfg(not(target_arch = "wasm32"))]
use {
    bevy::tasks::{IoTaskPool, Task, futures::check_ready},
    cyrus_assets::install::GameInstall,
    cyrus_assets::startup::movie_native::prepare,
    std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
};

#[derive(Resource, Default)]
pub(super) struct MoviePlayback {
    new_game: bool,
    /// A gameplay script's movie is loading or playing; the world it paused resumes afterwards.
    /// Holds the `LoadWorld` destination that was waiting behind it.
    script: MovieReturn,
    #[cfg(not(target_arch = "wasm32"))]
    load: Option<Task<anyhow::Result<(Prepared, Decoder)>>>,
    #[cfg(target_arch = "wasm32")]
    load: Option<Handle<Prepared>>,
    playing: Option<Playing>,
}
/// The owner resumed when a movie finishes or fails.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum MovieReturn {
    #[default]
    Menu,
    Script {
        then_load: Option<[i32; 3]>,
    },
}

impl MoviePlayback {
    /// No movie is loading or playing.
    pub(super) fn idle(&self) -> bool {
        self.load.is_none() && self.playing.is_none()
    }
}
struct Playing {
    movie: Prepared,
    decoder: Decoder,
    /// One decoder per skip point, already decoded up to it and waiting on its bounded
    /// channel, so a skip swaps decoders instead of decoding every frame before it.
    /// `None` until the first picture is shown, so they do not delay it.
    #[cfg(not(target_arch = "wasm32"))]
    prefetched: Option<Vec<(u32, Decoder)>>,
    image: Handle<Image>,
    #[cfg(not(target_arch = "wasm32"))]
    audio: Option<Handle<StreamingAudio>>,
    elapsed: f64,
    next_frame: u32,
    started: bool,
    audio_started: bool,
}
use cyrus_audio::CinematicAudio;
#[cfg(not(target_arch = "wasm32"))]
type NativeFrame = (u32, NativeImage, Option<StreamingAudio>);

/// Keep delta-decoded indices until the movie clock selects a presentation.
/// Rasterizing queued, already-late pictures makes video fall behind independent audio.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
struct NativeImage {
    indices: Vec<u8>,
    palette: Box<[[u8; 3]; 256]>,
}
#[cfg(not(target_arch = "wasm32"))]
type DecodedImage = NativeImage;
#[cfg(target_arch = "wasm32")]
type DecodedImage = Vec<u8>;

/// Dropping it disconnects the channel, which stops the decoding thread.
struct Decoder {
    #[cfg(not(target_arch = "wasm32"))]
    frames: Mutex<mpsc::Receiver<anyhow::Result<NativeFrame>>>,
    /// The first frame, received while the movie was still loading.
    #[cfg(not(target_arch = "wasm32"))]
    first: Option<anyhow::Result<NativeFrame>>,
    #[cfg(not(target_arch = "wasm32"))]
    audio: Option<StreamingAudio>,
    #[cfg(not(target_arch = "wasm32"))]
    requested: Arc<AtomicU32>,
    #[cfg(target_arch = "wasm32")]
    frames: Mutex<super::movie_stream::BrowserMovie>,
}
impl Decoder {
    fn next(&mut self, due: u32, next_frame: u32) -> anyhow::Result<Option<(u32, DecodedImage)>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.requested.store(due, Ordering::Relaxed);
            let _ = next_frame;
            let frame = match self.first.take() {
                Some(frame) => frame,
                None => match self
                    .frames
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .try_recv()
                {
                    Ok(frame) => frame,
                    Err(mpsc::TryRecvError::Empty) => return Ok(None),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        anyhow::bail!("Movie decoder disconnected before completion")
                    }
                },
            };
            frame.map(|(index, pixels, audio)| {
                self.audio = audio;
                Some((index, pixels))
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = due;
            Ok(self
                .frames
                .get_mut()
                .unwrap()
                .next()
                .map(|pixels| (next_frame, pixels)))
        }
    }
}

pub(super) fn register(app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    app.add_audio_source::<StreamingAudio>();
    #[cfg(target_arch = "wasm32")]
    cyrus_assets::movie::register(app);
    app.add_message::<MovieRequest>()
        .init_resource::<MoviePlayback>()
        .add_systems(
            Update,
            drive
                .after(super::menu::drive)
                .after(super::menu::launch)
                .run_if(in_state(AppState::Menu)),
        )
        .add_systems(
            Update,
            ending.before(drive).run_if(in_state(AppState::Menu)),
        )
        .add_systems(
            Update,
            script_movie.before(drive).run_if(in_state(AppState::Menu)),
        )
        .add_systems(OnExit(AppState::Menu), cleanup);
}

/// `WonGame` index of `WIN.SMK` among the installed MENU.INI movies.
const ENDING_MOVIE: usize = 4;

/// Runs the ending's movie once the book menu exists: effects stop, the CD pauses with the movie
/// (the music owner pauses while a cinematic plays) and `WIN.SMK` plays; the credits scroll follows
/// it and the book follows the credits.
fn ending(
    mut commands: Commands,
    entry: Option<Res<cyrus_script::script::EndingEntry>>,
    menu: Option<Res<MenuState>>,
    mut movies: MessageWriter<MovieRequest>,
    mut sounds: Option<MessageWriter<cyrus_audio::sound::SoundRequest>>,
) {
    if entry.is_none() || menu.is_none() {
        return;
    }
    commands.remove_resource::<cyrus_script::script::EndingEntry>();
    if let Some(sounds) = sounds.as_mut() {
        sounds.write(cyrus_audio::sound::SoundRequest::StopAll);
    }
    commands.insert_resource(super::credits::CreditsPending);
    movies.write(MovieRequest::Menu(ENDING_MOVIE));
}

/// Plays a gameplay script's movie once the book menu exists; the world resumes when it ends.
fn script_movie(
    mut commands: Commands,
    entry: Option<Res<cyrus_script::script::ScriptMovieEntry>>,
    menu: Option<Res<MenuState>>,
    mut movies: MessageWriter<MovieRequest>,
) {
    let (Some(entry), Some(_)) = (entry, menu) else {
        return;
    };
    movies.write(MovieRequest::Script(entry.index, entry.then_load));
    commands.remove_resource::<cyrus_script::script::ScriptMovieEntry>();
}

/// A script movie is over, played or not: the paused world resumes, after requesting the world load
/// that was waiting behind it.
fn resume_script_world(commands: &mut Commands, menu: &mut MenuState, then_load: Option<[i32; 3]>) {
    if let Some(destination) = then_load
        && let Err(error) = cyrus_script::script::request_world(commands, destination)
    {
        menu.unavailable = Some(format!("{error:#}"));
    }
    menu.resume_game = true;
}

/// Decodes on a thread from one-based `frame` on; Smacker frames are deltas, so
/// earlier frames are decoded but not sent.
#[cfg(not(target_arch = "wasm32"))]
fn decode(movie: &Prepared, frame: u32) -> anyhow::Result<Decoder> {
    let source = movie.source.clone();
    let (sender, receiver) = mpsc::sync_channel(2);
    let requested = Arc::new(AtomicU32::new(frame));
    let worker_requested = requested.clone();
    let frames = movie.metadata.frames;
    let name = movie.metadata.definition.name.clone();
    let start =
        Duration::from_micros(u64::from(frame - 1) * u64::from(movie.metadata.frame_micros));
    let has_audio = movie.metadata.has_audio;
    let frame_micros = movie.metadata.frame_micros;
    let format = movie.metadata.codec_format();
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<()> {
            let mut packets = Packets::new(source.open()?, 0x80)?;
            format.validate(&packets.codec)?;
            let info = packets.codec.info();
            anyhow::ensure!(
                info.frame_count == frames
                    && (info.microseconds_per_frame - f64::from(frame_micros)).abs() < 0.5,
                "movie changed during preparation"
            );
            let mut audio = if has_audio {
                Some(StreamingAudio::prepare(&source, start, name.clone())?)
            } else {
                None
            };
            for index in 1..=frames {
                anyhow::ensure!(
                    packets
                        .advance()
                        .map_err(|error| anyhow::anyhow!("frame {index}: {error:#}"))?,
                    "missing frame {index}"
                );
                if index >= frame && index >= worker_requested.load(Ordering::Relaxed) {
                    let pixels = NativeImage {
                        indices: packets.codec.video_data().to_vec(),
                        palette: Box::new(*packets.codec.palette()),
                    };
                    if sender.send(Ok((index, pixels, audio.take()))).is_err() {
                        break;
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            let _ = sender.send(Err(anyhow::anyhow!("movie {name}: {error:#}")));
        }
    });
    Ok(Decoder {
        frames: Mutex::new(receiver),
        first: None,
        audio: None,
        requested,
    })
}

#[cfg(target_arch = "wasm32")]
fn decode(movie: &Prepared, _: u32) -> anyhow::Result<Decoder> {
    Ok(Decoder {
        frames: Mutex::new(super::movie_stream::BrowserMovie::new(movie)?),
    })
}

/// Expand a validated indexed frame using the shared cinematic raster contract.
pub(super) fn stretch(indices: &[u8], palette: &[[u8; 3]; 256]) -> Vec<u8> {
    super::movie_raster::expand(indices, palette)
}

fn skip_point(movie: &MovieDefinition, frame: u32) -> Option<u32> {
    movie.keys.iter().copied().find(|key| *key > frame)
}

pub(super) fn drive(
    runtime: (Commands, Query<Entity, With<CinematicAudio>>),
    #[cfg(not(target_arch = "wasm32"))] install: Res<GameInstall>,
    #[cfg(target_arch = "wasm32")] assets: Res<AssetServer>,
    #[cfg(target_arch = "wasm32")] mut prepared: ResMut<Assets<Prepared>>,
    mut requests: MessageReader<MovieRequest>,
    state: (
        ResMut<MoviePlayback>,
        ResMut<MenuState>,
        Res<super::LaunchRequest>,
        Option<ResMut<cyrus_game::MovieUnlocks>>,
    ),
    input: (Res<Time<Real>>, Res<ButtonInput<KeyCode>>),
    rendering: (
        ResMut<Assets<Image>>,
        Query<&mut Sprite, With<StartupContent>>,
    ),
    #[cfg(not(target_arch = "wasm32"))] audio: (
        ResMut<Assets<StreamingAudio>>,
        Query<&AudioSink, With<CinematicAudio>>,
    ),
) {
    let (mut commands, audio_players) = runtime;
    #[cfg(not(target_arch = "wasm32"))]
    let (mut sources, sinks) = audio;
    let (mut playback, mut menu, launch, mut unlocks) = state;
    let (mut images, mut sprite) = rendering;
    for request in requests.read() {
        if playback.load.is_some() || playback.playing.is_some() {
            continue;
        }
        if launch.skip_movies {
            match request {
                MovieRequest::NewGame => {
                    menu.enter_world = Some(crate::menu::NewGameRoute::SkippedIntroduction);
                    menu.ready = false;
                    continue;
                }
                MovieRequest::Script(_, then_load) => {
                    resume_script_world(&mut commands, &mut menu, *then_load);
                    continue;
                }
                MovieRequest::Menu(_) => {}
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let root = install.root.clone();
        let index = match request {
            MovieRequest::Menu(index) | MovieRequest::Script(index, _) => *index,
            MovieRequest::NewGame => 0,
        };
        playback.script = match request {
            MovieRequest::Script(_, then_load) => MovieReturn::Script {
                then_load: *then_load,
            },
            _ => MovieReturn::Menu,
        };
        // Playing a movie sets its unlock flag before playback.
        if let Some(unlocks) = unlocks.as_mut() {
            unlocks.unlock(index);
            menu.movie_unlocks = **unlocks;
        }
        playback.new_game = matches!(request, MovieRequest::NewGame);
        // The CD pauses from the request, not the first frame, and resumes when the movie ends.
        commands.spawn(CinematicAudio);
        menu.movie = Some(MovieStatus {
            name: String::new(),
            frame: 0,
            frames: 0,
            loading: true,
        });
        menu.ready = false;
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Decode the first frame in the same task, so it shows as soon as loading ends.
            playback.load = Some(IoTaskPool::get().spawn(async move {
                let movie = prepare(&root, index)?;
                let mut decoder = decode(&movie, 1)?;
                decoder.first = decoder
                    .frames
                    .get_mut()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .recv()
                    .ok();
                Ok((movie, decoder))
            }));
        }
        #[cfg(target_arch = "wasm32")]
        {
            playback.load = Some(assets.load(format!("cache://movies/{index}.movie")));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let loaded = playback.load.as_mut().and_then(check_ready);
    #[cfg(target_arch = "wasm32")]
    let loaded = playback.load.as_ref().and_then(|handle| {
        if let Some(bevy::asset::LoadState::Failed(error)) = assets.get_load_state(handle.id()) {
            Some(Err(anyhow::anyhow!("{error}")))
        } else {
            prepared
                .remove(handle.id())
                .map(|movie| decode(&movie, 1).map(|decoder| (movie, decoder)))
        }
    });
    if let Some(result) = loaded {
        playback.load = None;
        match result.map(|(movie, decoder)| Playing {
            movie,
            decoder,
            #[cfg(not(target_arch = "wasm32"))]
            prefetched: None,
            image: Handle::default(),
            #[cfg(not(target_arch = "wasm32"))]
            audio: None,
            elapsed: 0.0,
            next_frame: 1,
            started: false,
            audio_started: false,
        }) {
            Ok(playing) => {
                menu.movie = Some(MovieStatus {
                    name: playing.movie.metadata.definition.name.clone(),
                    frame: 0,
                    frames: playing.movie.metadata.frames,
                    loading: true,
                });
                playback.playing = Some(playing);
            }
            Err(error) => {
                for entity in &audio_players {
                    commands.entity(entity).despawn();
                }
                playback.new_game = false;
                menu.movie = None;
                menu.unavailable = Some(format!("Movie unavailable: {error:#}"));
                menu.dirty = true;
                if let MovieReturn::Script { then_load } = std::mem::take(&mut playback.script) {
                    resume_script_world(&mut commands, &mut menu, then_load);
                }
            }
        }
    }
    let Some(playing) = playback.playing.as_mut() else {
        return;
    };
    let mut finished = false;
    let mut failure = None;
    let frame_seconds = f64::from(playing.movie.metadata.frame_micros) / 1_000_000.0;
    if playing.started {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(source) = playing
                .audio
                .as_ref()
                .and_then(|handle| sources.get(handle))
            {
                failure = source.error();
                if !sinks.is_empty() {
                    playing.elapsed = source
                        .elapsed()
                        .unwrap_or(playing.elapsed + input.0.delta_secs_f64());
                } else {
                    playing.elapsed += input.0.delta_secs_f64();
                }
            } else {
                playing.elapsed += input.0.delta_secs_f64();
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            playing.elapsed = playing.decoder.frames.get_mut().unwrap().elapsed();
        }
    }
    // The activation key from this update starts playback; it must not also skip it.
    if playing.started && input.1.get_just_pressed().next().is_some() {
        let current = menu.movie.as_ref().map_or(0, |m| m.frame);
        if let Some(frame) = skip_point(&playing.movie.metadata.definition, current) {
            #[cfg(not(target_arch = "wasm32"))]
            let sought = playing
                .prefetched
                .as_mut()
                .and_then(|prefetched| {
                    let index = prefetched.iter().position(|(key, _)| *key == frame)?;
                    Some(prefetched.remove(index).1)
                })
                .map_or_else(|| decode(&playing.movie, frame), Ok)
                .map(|decoder| {
                    playing.decoder = decoder;
                    playing.audio = None;
                });
            #[cfg(target_arch = "wasm32")]
            let sought = playing.decoder.frames.get_mut().unwrap().seek(frame);
            match sought {
                Ok(()) => {
                    playing.next_frame = frame;
                    playing.elapsed = f64::from(frame - 1) * frame_seconds;
                    playing.started = false;
                    playing.audio_started = false;
                    if let Some(status) = menu.movie.as_mut() {
                        status.loading = true;
                    }
                    // The old stream goes, but the movie stays active so the CD does not resume mid-skip.
                    for entity in &audio_players {
                        commands.entity(entity).despawn();
                    }
                    commands.spawn(CinematicAudio);
                }
                Err(error) => failure = Some(error.to_string()),
            }
        } else {
            finished = true;
        }
    }
    #[cfg(target_arch = "wasm32")]
    if let Err(error) = playing
        .decoder
        .frames
        .get_mut()
        .unwrap()
        .pump(playing.elapsed)
    {
        failure = Some(format!("{error:#}"));
    }
    let due = if playing.started {
        ((playing.elapsed / frame_seconds).floor() as u32).saturating_add(1)
    } else {
        playing.next_frame
    };
    let mut pixels = None;
    #[cfg(target_arch = "wasm32")]
    let decode_started = bevy::platform::time::Instant::now();
    while !finished
        && failure.is_none()
        && playing.next_frame <= due.min(playing.movie.metadata.frames)
    {
        #[cfg(target_arch = "wasm32")]
        if decode_started.elapsed() >= BROWSER_DECODE_BUDGET {
            break;
        }
        let result = playing
            .decoder
            .next(due.min(playing.movie.metadata.frames), playing.next_frame);
        match result {
            Ok(Some((index, frame))) => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(audio) = playing.decoder.audio.take() {
                    playing.audio = Some(sources.add(audio));
                }
                playing.next_frame = index + 1;
                if let Some(status) = menu.movie.as_mut() {
                    status.frame = index;
                    status.loading = false;
                }
                pixels = Some(frame);
                playing.started = true;
            }
            Err(error) => {
                failure = Some(error.to_string());
                break;
            }
            Ok(None) => break,
        }
    }
    if let Some(frame) = pixels.filter(|_| failure.is_none() && !finished) {
        // Decode every delta, but expand only the latest picture selected by the
        // audio-owned movie clock. Queued obsolete pictures need no presentation work.
        #[cfg(not(target_arch = "wasm32"))]
        let mut pixels = stretch(&frame.indices, &frame.palette);
        #[cfg(target_arch = "wasm32")]
        let mut pixels = frame;
        let frame = menu
            .movie
            .as_ref()
            .expect("a playing movie supplies pixels")
            .frame;
        let subtitles = menu
            .preferences
            .as_ref()
            .is_some_and(|p| p.values[&504] != 0);
        paint_subtitles(
            &mut pixels,
            &playing.movie.metadata.font,
            &playing.movie.metadata.subtitle_palette,
            &playing.movie.metadata.definition,
            frame,
            subtitles,
        );
        let image = Image::new(
            bevy::render::render_resource::Extent3d {
                width: 640,
                height: 480,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            pixels,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::default(),
        );
        // The default handle names the engine's shared fallback texture.
        if playing.image == Handle::default() {
            playing.image = images.add(image);
        } else if let Some(mut previous) = images.get_mut(&playing.image) {
            *previous = image;
        } else {
            playing.image = images.add(image);
        }
        if let Ok(mut sprite) = sprite.single_mut() {
            sprite.image = playing.image.clone();
        }
        // A failed prefetch only loses the shortcut: the skip decodes it again and reports.
        #[cfg(not(target_arch = "wasm32"))]
        if playing.prefetched.is_none() {
            let movie = &playing.movie;
            playing.prefetched = Some(
                movie
                    .metadata
                    .definition
                    .keys
                    .iter()
                    .filter_map(|&key| Some((key, decode(movie, key).ok()?)))
                    .collect(),
            );
        }
        if !playing.audio_started {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(audio) = &playing.audio {
                commands.spawn((
                    CinematicAudio,
                    AudioPlayer(audio.clone()),
                    PlaybackSettings::DESPAWN,
                ));
            }
            #[cfg(target_arch = "wasm32")]
            playing.decoder.frames.get_mut().unwrap().start();
            playing.audio_started = true;
        }
    }
    if playing.next_frame > playing.movie.metadata.frames
        && playing.elapsed >= f64::from(playing.movie.metadata.frames) * frame_seconds
    {
        finished = true;
    }
    if finished || failure.is_some() {
        for entity in &audio_players {
            commands.entity(entity).despawn();
        }
        // Preservation engine/startup.md: Introduction completion enters at a half turn.
        menu.enter_world = (failure.is_none() && playback.new_game)
            .then_some(crate::menu::NewGameRoute::RetailIntroduction);
        playback.new_game = false;
        playback.playing = None;
        menu.movie = None;
        menu.dirty = true;
        if let Some(error) = failure {
            menu.unavailable = Some(error);
        }
        if let MovieReturn::Script { then_load } = std::mem::take(&mut playback.script) {
            resume_script_world(&mut commands, &mut menu, then_load);
        }
    }
}

fn subtitle_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut search = 35;
    while search + 1 < text.len() {
        if text.as_bytes()[search] == b' ' {
            lines.push(&text[start..search]);
            start = search + 1;
            search += 35;
        }
        search += 1;
    }
    lines.push(&text[start..]);
    lines
}

/// The player's REDSEL copy (value pair 255,180): main alpha 180, shadow alpha 180 × 200 / 256 = 140, offset (2, 2).
const SUBTITLE_ALPHA: [u8; 2] = [180, 140];
const SUBTITLE_SHADOW: i32 = 2;

fn paint_subtitles(
    pixels: &mut [u8],
    font: &cyrus_text::Font,
    palette: &[[u8; 3]],
    movie: &MovieDefinition,
    frame: u32,
    enabled: bool,
) {
    let Some(subtitle) = movie
        .subtitles
        .iter()
        .find(|s| s.start <= frame && frame < s.stop && (enabled || s.always))
    else {
        return;
    };
    let lines = subtitle_lines(&subtitle.text);
    for (row, line) in lines.iter().enumerate() {
        let x = 320 - font.width(line) / 2;
        let y = 470 - (lines.len() - row) as i32 * i32::from(font.line_height);
        let mut pen = x;
        for ch in line.bytes() {
            for (offset, alpha, shadow) in [
                (SUBTITLE_SHADOW, SUBTITLE_ALPHA[1], true),
                (0, SUBTITLE_ALPHA[0], false),
            ] {
                font.draw_char(ch, [pen + offset, y + offset], |x, y, index| {
                    if (0..640).contains(&x) && (0..480).contains(&y) {
                        let colour = if shadow {
                            [0; 3]
                        } else {
                            palette[usize::from(index)]
                        };
                        let at = (y as usize * 640 + x as usize) * 4;
                        super::movie_raster::blend(&mut pixels[at..at + 4], colour, alpha);
                    }
                });
            }
            pen += font.advance(ch);
        }
    }
}

fn cleanup(
    mut commands: Commands,
    mut playback: ResMut<MoviePlayback>,
    audio: Query<Entity, With<CinematicAudio>>,
) {
    *playback = MoviePlayback::default();
    for entity in &audio {
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests;
