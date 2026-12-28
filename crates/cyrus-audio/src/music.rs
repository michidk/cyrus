//! Background music: Red Book audio tracks of the game CD, which the GOG
//! release ships as the cue sheet `game.ins` and image `game.gog` next to the
//! install directory. A CD-edition install without them reads the ripped
//! `Soundtrack/` MP3s placed beside it instead (`cyrus_assets::music::music_source`).
//!
//! Entering a world whose `WORLD.INI` `world_redbook` is a positive track
//! number starts that track unless it is already playing, so worlds sharing a
//! track keep it running. A missing entry (or `-1`) keeps the current track;
//! `0` or another negative value stops the music. A different track stops the
//! playing one when the world request begins, so the loading screen is silent,
//! and the new track starts once gameplay is admitted. The startup book menu
//! restarts track 2 from its beginning. A completed track repeats only while
//! the world runs. The book leaves current playback unchanged and does not
//! replay a completed track. `SYSTEM.INI` `redbook` disables music.
//!
//! Volume: the engine clamps `redbook_volume` to 0..=255 and halves it for
//! the 0..=127 Miles drive call. DOSBox's CD channel level is twice that
//! integer out of 255. The shipped 200 therefore plays at 200/255 linear gain.
//! Facts: released preservation `docs/engine/music.md#volume` and
//! `docs/config/system-ini.md`. The Music slider writes trunc(slider * 12.8)
//! through this same conversion. Zero pauses the CD until the slider leaves
//! zero. Movies pause and resume CD playback without restarting the track.
//!
//! Both music modes mute leading CD-ROM data-sector bytes in the GOG image
//! without changing track length or timing (preservation `docs/engine/music.md`).
//!
//! During the ending, `CreditsPlaying` requests track 2 (the book track) and
//! stops it when the credits finish or are escaped. `EndingEntry` suppresses
//! the normal menu-track restart while the ending movie and credits are being
//! presented. This follows the installed MENU.INI/music contract; the host
//! owns the movie and credits state transitions.

use bevy::audio::{AudioPlayer, AudioSource};
use bevy::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use bevy::tasks::{IoTaskPool, Task, futures::check_ready};
#[cfg(not(target_arch = "wasm32"))]
use cyrus_assets::install::GameInstall;
#[cfg(not(target_arch = "wasm32"))]
use cyrus_assets::music::{music_source, read_track, world_track};
use cyrus_assets::sound::SoundSettings;
use cyrus_world::lifecycle::{CurrentScene, SceneRequest};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_arch = "wasm32", test))]
mod browser_owners;
mod checkpoint;
pub use checkpoint::{MusicCandidate, MusicSnapshot, MusicTransport};

pub struct MusicPlugin;

impl Plugin for MusicPlugin {
    fn build(&self, app: &mut App) {
        if app.is_plugin_added::<bevy::audio::AudioPlugin>() {
            #[cfg(not(target_arch = "wasm32"))]
            bevy::audio::AddAudioSource::add_audio_source::<MusicTransport>(app);
            #[cfg(target_arch = "wasm32")]
            {
                app.init_asset::<MusicTransport>();
                browser::register(app);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let credits_track = credits_track.run_if(resource_exists::<GameInstall>);
        #[cfg(target_arch = "wasm32")]
        let credits_track = credits_track;
        app.init_resource::<Music>()
            .add_systems(OnEnter(cyrus_game::AppState::Menu), start_menu_track)
            .add_systems(OnExit(cyrus_game::AppState::Menu), cancel_menu_track)
            .add_systems(
                Update,
                (
                    stop_for_world_entry.run_if(resource_exists_and_changed::<SceneRequest>),
                    start_world_track,
                    start_menu_track
                        .run_if(resource_exists::<PendingMenuMusic>)
                        .run_if(in_state(cyrus_game::AppState::Menu)),
                    apply_volume.run_if(resource_exists_and_changed::<SoundSettings>),
                    credits_track,
                    finish_track,
                    replay_track,
                    pause_track,
                    finish_restoration,
                )
                    .chain()
                    .after(crate::ApplyPreferences)
                    .after(cyrus_world::lifecycle::WorldChange),
            );
    }
}

/// The last requested CD track, retained after playback finishes (1 is the data track).
#[derive(Resource)]
pub struct Music {
    pub track: Option<u32>,
    /// The drive's linear channel gain; full level until the installed setting is applied.
    pub gain: f32,
    /// World selection waits for its inputs; restored publication preserves the saved owner.
    world_selection: WorldSelection,
    /// Installed bytes retained for replay without repeating disk I/O.
    source: Option<AudioSource>,
    #[cfg(not(target_arch = "wasm32"))]
    load: Option<Task<Result<AudioSource, String>>>,
    #[cfg(target_arch = "wasm32")]
    load: Option<Handle<AudioSource>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorldSelection {
    Settled,
    Pending,
    AwaitingGameplay,
    Restored,
}

impl Music {
    /// Whether track selection or source preparation still prevents a complete checkpoint.
    /// Observing this state neither polls nor consumes the pending task.
    pub fn is_preparing(&self) -> bool {
        self.load.is_some() || self.world_selection == WorldSelection::Pending
    }
}

impl Default for Music {
    fn default() -> Self {
        Self {
            track: None,
            gain: 1.0,
            world_selection: WorldSelection::Settled,
            source: None,
            load: None,
        }
    }
}

/// The entity playing the current CD track.
#[derive(Component)]
#[cfg_attr(any(target_arch = "wasm32", test), component(on_remove = browser_owners::retire))]
pub struct MusicPlayer;

/// The CD track the startup book menu plays.
const MENU_TRACK: u32 = 2;

/// Drive gain after the engine's 0..=255 clamp and integer halving for Miles.
/// DOSBox maps the resulting 0..=127 drive value to an even channel level of 255.
/// This follows preservation's released music volume and SYSTEM.INI rules.
pub fn redbook_gain(volume: i32) -> f32 {
    ((volume.clamp(0, 255) / 2) * 2) as f32 / 255.0
}

fn music_enabled(
    settings: &Option<Res<SoundSettings>>,
    audio: &Option<Res<Assets<AudioSource>>>,
) -> bool {
    audio.is_some() && settings.as_ref().is_some_and(|s| s.music)
}

/// A copy of a prepared CD WAV with its leading CD-ROM data-sector bytes muted,
/// or `None` when the track starts with audio.
pub(crate) fn muted(source: &AudioSource) -> Option<AudioSource> {
    let data = source
        .bytes
        .get(..64)?
        .windows(4)
        .position(|tag| tag == b"data")?
        + 8;
    let mut bytes = source.bytes.to_vec();
    (cyrus_assets::disc::mute_leading_data_sectors(bytes.get_mut(data..)?) > 0).then(|| {
        AudioSource {
            bytes: bytes.into(),
        }
    })
}

/// Starts loading `track`; the playing track is replaced once it is read.
#[cfg(not(target_arch = "wasm32"))]
fn request(install: &GameInstall, music: &mut Music, track: u32) {
    let Some(cue) = music_source(install) else {
        return warn!(
            "music: no CD audio (game.ins or Soundtrack/) beside {}",
            install.root.display()
        );
    };
    music.world_selection = WorldSelection::Settled;
    music.track = Some(track);
    music.source = None;
    music.load = Some(IoTaskPool::get().spawn(async move {
        read_track(&cue, track).map(|bytes| AudioSource {
            bytes: bytes.into(),
        })
    }));
}

#[cfg(target_arch = "wasm32")]
fn request(assets: &AssetServer, music: &mut Music, track: u32) {
    music.world_selection = WorldSelection::Settled;
    music.track = Some(track);
    music.source = None;
    music.load = Some(assets.load(format!("cache://music/{track:02}.wav")));
}

/// Book entry retains its request until the installed audio settings are available.
#[derive(Resource)]
struct PendingMenuMusic;

fn cancel_menu_track(mut commands: Commands) {
    commands.remove_resource::<PendingMenuMusic>();
}

fn start_menu_track(
    mut commands: Commands,
    death: Option<Res<cyrus_script::script::DeathBookEntry>>,
    confirmation: Option<Res<cyrus_script::script::LastGameEntry>>,
    ending: Option<Res<cyrus_script::script::EndingEntry>>,
    #[cfg(not(target_arch = "wasm32"))] install: Res<GameInstall>,
    #[cfg(target_arch = "wasm32")] assets: Res<AssetServer>,
    enabled: (Option<Res<SoundSettings>>, Option<Res<Assets<AudioSource>>>),
    mut music: ResMut<Music>,
) {
    let (settings, audio) = enabled;
    commands.remove_resource::<PendingMenuMusic>();
    // The ending pauses the CD instead of starting the book's track.
    if death.is_some() || confirmation.is_some() || ending.is_some() {
        return;
    }
    if settings.is_none() || audio.is_none() {
        commands.insert_resource(PendingMenuMusic);
        return;
    }
    if music_enabled(&settings, &audio) {
        #[cfg(not(target_arch = "wasm32"))]
        request(&install, &mut music, MENU_TRACK);
        #[cfg(target_arch = "wasm32")]
        request(&assets, &mut music, MENU_TRACK);
    }
}

/// The ending's credits play the book's CD track and stop the CD when they end.
fn credits_track(
    mut commands: Commands,
    credits: Option<Res<cyrus_script::script::CreditsPlaying>>,
    #[cfg(not(target_arch = "wasm32"))] install: Res<GameInstall>,
    #[cfg(target_arch = "wasm32")] assets: Res<AssetServer>,
    enabled: (Option<Res<SoundSettings>>, Option<Res<Assets<AudioSource>>>),
    mut music: ResMut<Music>,
    playing: Query<Entity, With<MusicPlayer>>,
    mut was_playing: Local<bool>,
) {
    let (settings, audio) = enabled;
    let now = credits.is_some();
    if now == std::mem::replace(&mut *was_playing, now) {
        return;
    }
    if !now {
        for entity in &playing {
            commands.entity(entity).despawn();
        }
        music.load = None;
    } else if music_enabled(&settings, &audio) {
        #[cfg(not(target_arch = "wasm32"))]
        request(&install, &mut music, MENU_TRACK);
        #[cfg(target_arch = "wasm32")]
        request(&assets, &mut music, MENU_TRACK);
    }
}

fn stop_track(
    commands: &mut Commands,
    music: &mut Music,
    playing: &Query<Entity, With<MusicPlayer>>,
) {
    for entity in playing {
        commands.entity(entity).despawn();
    }
    music.track = None;
    music.load = None;
    music.source = None;
}

/// A world load stops the CD when it begins, ahead of the loading screen, if the
/// world names a different track; the new track starts once gameplay is admitted.
#[cfg(not(target_arch = "wasm32"))]
fn stop_for_world_entry(
    mut commands: Commands,
    #[cfg(not(target_arch = "wasm32"))] install: Option<Res<GameInstall>>,
    request: Res<SceneRequest>,
    mut music: ResMut<Music>,
    playing: Query<Entity, With<MusicPlayer>>,
) {
    if music.world_selection == WorldSelection::Restored {
        return;
    }
    let value = install.and_then(|install| world_track(&install, &request.0).ok());
    if let Some(value) = value
        && value != -1
        && u32::try_from(value).ok() != music.track
    {
        stop_track(&mut commands, &mut music, &playing);
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn stop_for_browser_world_entry(
    mut commands: Commands,
    bank: Option<Res<cyrus_assets::sound::MusicSettings>>,
    request: Res<SceneRequest>,
    mut music: ResMut<Music>,
    playing: Query<Entity, With<MusicPlayer>>,
) {
    if music.world_selection == WorldSelection::Restored {
        return;
    }
    let value = bank.and_then(|bank| bank.track_for_scene(&request.0));
    if let Some(value) = value
        && value != -1
        && u32::try_from(value).ok() != music.track
    {
        stop_track(&mut commands, &mut music, &playing);
    }
}

#[cfg(target_arch = "wasm32")]
use stop_for_browser_world_entry as stop_for_world_entry;

fn start_world_track(
    mut commands: Commands,
    #[cfg(not(target_arch = "wasm32"))] install: Option<Res<GameInstall>>,
    #[cfg(target_arch = "wasm32")] assets: Res<AssetServer>,
    current: Res<CurrentScene>,
    #[cfg(target_arch = "wasm32")] bank: Option<Res<cyrus_assets::sound::MusicSettings>>,
    (settings, audio): (Option<Res<SoundSettings>>, Option<Res<Assets<AudioSource>>>),
    mut music: ResMut<Music>,
    playing: Query<Entity, With<MusicPlayer>>,
) {
    if music.world_selection == WorldSelection::Restored {
        return;
    }
    let awaiting_gameplay = music.world_selection == WorldSelection::AwaitingGameplay;
    if current.is_changed() {
        music.world_selection = if current.name.is_empty() {
            WorldSelection::Settled
        } else {
            WorldSelection::Pending
        };
    }
    if music.world_selection != WorldSelection::Pending || settings.is_none() || audio.is_none() {
        return;
    }
    if !music_enabled(&settings, &audio) {
        music.world_selection = WorldSelection::Settled;
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let Some(install) = install else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    let value = match world_track(&install, &current.name) {
        Ok(value) => value,
        Err(e) => {
            music.world_selection = WorldSelection::Settled;
            return error!("music: scene {}: {e}", current.name);
        }
    };
    #[cfg(target_arch = "wasm32")]
    let value = {
        let (Some(bank), Some(world)) = (bank, current.world) else {
            return;
        };
        bank.world_tracks.get(&world).copied().unwrap_or(-1)
    };
    music.world_selection = WorldSelection::Settled;
    if value == -1
        || (u32::try_from(value).ok() == music.track
            && (!playing.is_empty() || music.load.is_some()))
    {
        if awaiting_gameplay && music.load.is_some() {
            music.world_selection = WorldSelection::AwaitingGameplay;
        }
        return;
    }
    stop_track(&mut commands, &mut music, &playing);
    if let Ok(track @ 1..) = u32::try_from(value) {
        #[cfg(not(target_arch = "wasm32"))]
        request(&install, &mut music, track);
        #[cfg(target_arch = "wasm32")]
        request(&assets, &mut music, track);
        music.world_selection = WorldSelection::AwaitingGameplay;
    }
}

// WorldChange runs first, so the restored scene's notification is consumed in this update.
fn finish_restoration(mut music: ResMut<Music>) {
    if music.world_selection == WorldSelection::Restored {
        music.world_selection = WorldSelection::Settled;
    }
}

fn finish_track(
    mut commands: Commands,
    mut music: ResMut<Music>,
    state: Option<Res<State<cyrus_game::AppState>>>,
    paused: Option<Res<cyrus_script::PausedGameplay>>,
    #[cfg(target_arch = "wasm32")] audio: Option<Res<Assets<AudioSource>>>,
    mut transports: Option<ResMut<Assets<MusicTransport>>>,
    settings: Option<Res<SoundSettings>>,
    (playing, movie): (
        Query<Entity, With<MusicPlayer>>,
        Query<(), With<crate::CinematicAudio>>,
    ),
    #[cfg(target_arch = "wasm32")] assets: Res<AssetServer>,
) {
    // A paused gameplay book retains admission; loading and startup menus do not.
    let admitted = state.is_some_and(|state| {
        *state.get() == cyrus_game::AppState::InGame
            || (*state.get() == cyrus_game::AppState::Menu && paused.is_some())
    });
    if music.world_selection == WorldSelection::AwaitingGameplay && !admitted {
        return;
    }
    let (Some(load), Some(transports)) = (music.load.as_mut(), transports.as_mut()) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    let Some(result) = check_ready(load) else {
        return;
    };
    #[cfg(target_arch = "wasm32")]
    let result = match assets.get_load_state(load.id()) {
        Some(bevy::asset::LoadState::Failed(error)) => {
            Err(format!("CD track {:?}: {error}", music.track))
        }
        Some(bevy::asset::LoadState::Loaded) => {
            let Some(source) = audio.as_ref().and_then(|audio| audio.get(load)).cloned() else {
                return;
            };
            Ok(source)
        }
        _ => return,
    };
    music.load = None;
    if music.world_selection == WorldSelection::AwaitingGameplay {
        music.world_selection = WorldSelection::Settled;
    }
    let source = match result {
        Ok(source) => source,
        Err(e) => {
            music.track = None;
            return error!("music: {e}");
        }
    };
    music.source = Some(source.clone());
    let source = muted(&source).unwrap_or(source);
    let transport = match MusicTransport::new(source) {
        Ok(transport) => transport,
        Err(error) => {
            music.track = None;
            return error!("music: preparing playback transport: {error:#}");
        }
    };
    for entity in &playing {
        commands.entity(entity).despawn();
    }
    let mut playback = transport
        .playback_settings()
        .with_volume(bevy::audio::Volume::Linear(music.gain));
    playback.paused = !movie.is_empty() || settings.is_some_and(|s| s.redbook_volume == 0);
    commands.spawn((
        MusicPlayer,
        AudioPlayer(transports.add(transport)),
        playback,
    ));
}

/// Requested tracks restart only during world execution, never inside the book or a movie.
fn replay_track(
    mut commands: Commands,
    music: Res<Music>,
    (state, credits): (
        Option<Res<State<cyrus_game::AppState>>>,
        Option<Res<cyrus_script::script::CreditsPlaying>>,
    ),
    settings: Option<Res<SoundSettings>>,
    mut transports: Option<ResMut<Assets<MusicTransport>>>,
    (playing, movie): (
        Query<(), With<MusicPlayer>>,
        Query<(), With<crate::CinematicAudio>>,
    ),
) {
    if !state.is_some_and(|state| *state.get() == cyrus_game::AppState::InGame)
        || !playing.is_empty()
        || !movie.is_empty()
        || credits.is_some()
        || music.load.is_some()
        || music.track.is_none()
        || !settings.as_ref().is_some_and(|settings| settings.music)
    {
        return;
    }
    let (Some(source), Some(transports)) = (music.source.as_ref(), transports.as_mut()) else {
        return;
    };
    let source = muted(source).unwrap_or_else(|| source.clone());
    match MusicTransport::new(source) {
        Ok(transport) => {
            let mut playback = transport
                .playback_settings()
                .with_volume(bevy::audio::Volume::Linear(music.gain));
            playback.paused = settings.is_some_and(|settings| settings.redbook_volume == 0);
            commands.spawn((
                MusicPlayer,
                AudioPlayer(transports.add(transport)),
                playback,
            ));
        }
        Err(error) => error!("music: replaying CD track {:?}: {error:#}", music.track),
    }
}

/// Applies a changed `redbook_volume` through the engine clamp and drive conversion.
fn apply_volume(
    settings: Res<SoundSettings>,
    global: Option<Res<bevy::audio::GlobalVolume>>,
    mut music: ResMut<Music>,
    mut sinks: Query<&mut bevy::audio::AudioSink, With<MusicPlayer>>,
    mut playback: Query<&mut PlaybackSettings, With<MusicPlayer>>,
) {
    music.gain = redbook_gain(settings.redbook_volume);
    for mut settings in &mut playback {
        settings.volume = bevy::audio::Volume::Linear(music.gain);
    }
    // Bevy applies the global volume only when a sink starts; a direct change must include it.
    let global = global.map_or(1.0, |global| global.volume.to_linear());
    for mut sink in &mut sinks {
        use bevy::audio::AudioSinkPlayback;
        sink.set_volume(bevy::audio::Volume::Linear(music.gain * global));
    }
}

/// Pauses the CD while `redbook_volume` is 0 or a movie plays, and resumes it otherwise.
fn pause_track(
    settings: Option<Res<SoundSettings>>,
    movie: Query<(), With<crate::CinematicAudio>>,
    sinks: Query<&bevy::audio::AudioSink, With<MusicPlayer>>,
    mut playback: Query<&mut PlaybackSettings, With<MusicPlayer>>,
) {
    use bevy::audio::AudioSinkPlayback;
    let paused = !movie.is_empty() || settings.is_some_and(|s| s.redbook_volume == 0);
    for mut settings in &mut playback {
        settings.paused = paused;
    }
    for sink in &sinks {
        if paused && !sink.is_paused() {
            sink.pause();
        } else if !paused && sink.is_paused() {
            sink.play();
        }
    }
}

#[cfg(test)]
mod tests;
