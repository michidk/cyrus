//! Tests for `movie`.
use super::*;
#[cfg(not(target_arch = "wasm32"))]
use cyrus_assets::movie::MovieSubtitle;

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn movie_frames_publish_to_one_owned_image_without_changing_the_fallback() {
    let mut world = World::new();
    world.insert_resource(GameInstall {
        root: Default::default(),
    });
    world.init_resource::<Messages<MovieRequest>>();
    world.init_resource::<crate::LaunchRequest>();
    world.init_resource::<Time<Real>>();
    world.init_resource::<ButtonInput<KeyCode>>();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<Assets<StreamingAudio>>();
    let fallback = Handle::<Image>::default();
    let sentinel = Image::default();
    world
        .resource_mut::<Assets<Image>>()
        .insert(&fallback, sentinel.clone())
        .unwrap();
    let sprite = world.spawn((StartupContent, Sprite::default())).id();
    let mut menu = MenuState::default();
    menu.movie = Some(MovieStatus {
        name: "synthetic.smk".into(),
        frame: 0,
        frames: 5,
        loading: true,
    });
    world.insert_resource(menu);
    let (sender, receiver) = mpsc::channel();
    world.insert_resource(MoviePlayback {
        playing: Some(Playing {
            movie: Prepared {
                source: cyrus_assets::movie::MovieInput::File(Default::default()),
                metadata: cyrus_assets::movie::MovieMetadata {
                    definition: MovieDefinition {
                        name: "synthetic.smk".into(),
                        keys: Vec::new(),
                        subtitles: Vec::new(),
                    },
                    frames: 5,
                    frame_micros: 1000,
                    has_audio: false,
                    font: default(),
                    subtitle_palette: vec![[0; 3]; 256],
                },
            },
            decoder: Decoder {
                frames: Mutex::new(receiver),
                first: None,
                audio: None,
                requested: Arc::new(AtomicU32::new(1)),
            },
            prefetched: Some(Vec::new()),
            image: default(),
            audio: None,
            elapsed: 0.0,
            next_frame: 1,
            started: false,
            audio_started: false,
        }),
        ..default()
    });
    let mut owned = None;
    for (index, (ordinal, rgba)) in [
        (1, [12, 34, 56, 255]),
        (2, [78, 90, 123, 255]),
        (4, [210, 12, 34, 255]),
    ]
    .into_iter()
    .enumerate()
    {
        let frame = NativeImage {
            indices: vec![0; 640 * 240],
            palette: Box::new([rgba[..3].try_into().unwrap(); 256]),
        };
        let pixels = stretch(&frame.indices, &frame.palette);
        sender.send(Ok((ordinal, frame, None))).unwrap();
        world
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(index as u64));
        world.run_system_cached(drive).unwrap();
        let playing = world.resource::<MoviePlayback>().playing.as_ref().unwrap();
        assert_eq!(playing.next_frame, ordinal + 1);
        assert_eq!(
            world.resource::<MenuState>().movie.as_ref().unwrap().frame,
            ordinal
        );
        let images = world.resource::<Assets<Image>>();
        let unchanged = images.get(&fallback).unwrap();
        assert!(
            unchanged.data == sentinel.data,
            "shared fallback pixels changed"
        );
        assert_eq!(unchanged.texture_descriptor, sentinel.texture_descriptor);
        assert_ne!(playing.image, fallback);
        assert!(playing.image.is_strong());
        assert_eq!(world.get::<Sprite>(sprite).unwrap().image, playing.image);
        if let Some(owned) = &owned {
            assert_eq!(&playing.image, owned, "later frames must retain the image");
        } else {
            owned = Some(playing.image.clone());
        }
        let published = images.get(&playing.image).unwrap();
        assert_eq!(published.data.as_ref().unwrap(), &pixels);
        assert_eq!(published.width(), 640);
        assert_eq!(published.height(), 480);
        assert_eq!(images.len(), 2, "each movie owns only one image");
    }
}

#[test]
fn ending_plays_movie_four_once_after_the_book_exists_and_stops_effects() {
    use bevy::ecs::system::RunSystemOnce;
    use cyrus_audio::sound::SoundRequest;
    let mut world = World::new();
    world.init_resource::<Messages<MovieRequest>>();
    world.init_resource::<Messages<SoundRequest>>();
    world.insert_resource(cyrus_script::script::EndingEntry);
    world.run_system_once(ending).unwrap();
    assert!(
        world.contains_resource::<cyrus_script::script::EndingEntry>(),
        "the ending waits for the book menu"
    );
    assert!(
        world
            .resource_mut::<Messages<MovieRequest>>()
            .drain()
            .next()
            .is_none()
    );
    world.init_resource::<MenuState>();
    world.run_system_once(ending).unwrap();
    world.run_system_once(ending).unwrap();
    assert!(!world.contains_resource::<cyrus_script::script::EndingEntry>());
    let movies: Vec<_> = world
        .resource_mut::<Messages<MovieRequest>>()
        .drain()
        .collect();
    assert!(matches!(movies.as_slice(), [MovieRequest::Menu(4)]));
    let sounds: Vec<_> = world
        .resource_mut::<Messages<SoundRequest>>()
        .drain()
        .collect();
    assert_eq!(sounds, [SoundRequest::StopAll]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn skip_movies_enters_the_world_without_loading_the_introduction() {
    let mut world = World::new();
    world.insert_resource(GameInstall {
        root: Default::default(),
    });
    world.init_resource::<Messages<MovieRequest>>();
    world.insert_resource(crate::LaunchRequest::new(false, None, true));
    world.init_resource::<Time<Real>>();
    world.init_resource::<ButtonInput<KeyCode>>();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<Assets<StreamingAudio>>();
    world.init_resource::<MenuState>();
    world.init_resource::<MoviePlayback>();
    world
        .resource_mut::<Messages<MovieRequest>>()
        .write(MovieRequest::NewGame);
    world.run_system_cached(drive).unwrap();
    let menu = world.resource::<MenuState>();
    assert_eq!(
        menu.enter_world,
        Some(crate::menu::NewGameRoute::SkippedIntroduction)
    );
    assert!(menu.movie.is_none());
    assert!(world.resource::<MoviePlayback>().load.is_none());
}

#[test]
fn script_movie_entry_is_taken_once_the_book_exists() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    world.init_resource::<Messages<MovieRequest>>();
    world.insert_resource(cyrus_script::script::ScriptMovieEntry {
        index: 7,
        then_load: Some([3, 0, 0]),
    });
    world.run_system_once(script_movie).unwrap();
    assert!(world.contains_resource::<cyrus_script::script::ScriptMovieEntry>());
    world.init_resource::<MenuState>();
    world.run_system_once(script_movie).unwrap();
    assert!(!world.contains_resource::<cyrus_script::script::ScriptMovieEntry>());
    let requests: Vec<_> = world
        .resource_mut::<Messages<MovieRequest>>()
        .drain()
        .collect();
    assert!(matches!(
        requests.as_slice(),
        [MovieRequest::Script(7, Some([3, 0, 0]))]
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn requesting_a_movie_sets_its_unlock_flag_before_playback() {
    bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    let mut world = World::new();
    world.insert_resource(GameInstall {
        root: Default::default(),
    });
    world.init_resource::<Messages<MovieRequest>>();
    world.init_resource::<crate::LaunchRequest>();
    world.init_resource::<Time<Real>>();
    world.init_resource::<ButtonInput<KeyCode>>();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<Assets<StreamingAudio>>();
    world.init_resource::<MenuState>();
    world.init_resource::<MoviePlayback>();
    world.init_resource::<cyrus_game::MovieUnlocks>();
    world
        .resource_mut::<Messages<MovieRequest>>()
        .write(MovieRequest::Menu(3));
    world.run_system_cached(drive).unwrap();
    assert!(world.resource::<cyrus_game::MovieUnlocks>().is_unlocked(3));
    assert!(world.resource::<MenuState>().movie_unlocks.is_unlocked(3));
    assert!(!world.resource::<cyrus_game::MovieUnlocks>().is_unlocked(2));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn movie_completion_enters_new_game_only_after_success() {
    for (new_game, complete, fail, script) in [
        (true, false, false, MovieReturn::Menu),
        (true, true, false, MovieReturn::Menu),
        (false, true, false, MovieReturn::Menu),
        (true, false, true, MovieReturn::Menu),
        (
            false,
            true,
            false,
            MovieReturn::Script {
                then_load: Some([7, 1, 0]),
            },
        ),
        (false, false, false, MovieReturn::Script { then_load: None }),
        (false, false, true, MovieReturn::Script { then_load: None }),
    ] {
        let mut world = World::new();
        world.insert_resource(GameInstall {
            root: Default::default(),
        });
        world.init_resource::<Messages<MovieRequest>>();
        world.init_resource::<crate::LaunchRequest>();
        world.init_resource::<Time<Real>>();
        world.init_resource::<ButtonInput<KeyCode>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<StreamingAudio>>();
        let mut menu = MenuState::default();
        menu.movie = Some(MovieStatus {
            name: "synthetic.smk".into(),
            frame: u32::from(complete),
            frames: 1,
            loading: !complete,
        });
        world.insert_resource(menu);
        let (sender, receiver) = mpsc::channel();
        let _sender = (!fail).then_some(sender);
        world.insert_resource(MoviePlayback {
            new_game,
            script,
            load: None,
            playing: Some(Playing {
                movie: Prepared {
                    source: cyrus_assets::movie::MovieInput::File(Default::default()),
                    metadata: cyrus_assets::movie::MovieMetadata {
                        definition: MovieDefinition {
                            name: "synthetic.smk".into(),
                            keys: Vec::new(),
                            subtitles: Vec::new(),
                        },
                        frames: 1,
                        frame_micros: 1000,
                        has_audio: false,
                        font: default(),
                        subtitle_palette: vec![[0; 3]; 256],
                    },
                },
                decoder: Decoder {
                    frames: Mutex::new(receiver),
                    first: None,
                    audio: None,
                    requested: Arc::new(AtomicU32::new(1)),
                },
                prefetched: Some(Vec::new()),
                image: default(),
                audio: None,
                elapsed: if complete { 0.001 } else { 0.0 },
                next_frame: if complete { 2 } else { 1 },
                started: complete,
                audio_started: false,
            }),
        });
        world.run_system_cached(drive).unwrap();
        let menu = world.resource::<MenuState>();
        assert_eq!(
            menu.enter_world,
            (new_game && complete && !fail)
                .then_some(crate::menu::NewGameRoute::RetailIntroduction)
        );
        // A script movie resumes its world whether it ended or failed, never before.
        assert_eq!(
            menu.resume_game,
            matches!(script, MovieReturn::Script { .. }) && (complete || fail)
        );
        assert_eq!(
            world.contains_resource::<cyrus_world::lifecycle::SceneRequest>(),
            script
                == MovieReturn::Script {
                    then_load: Some([7, 1, 0])
                }
                && complete
        );
        assert_eq!(menu.movie.is_some(), !complete && !fail);
        assert_eq!(menu.unavailable.is_some(), fail);
        if fail {
            assert!(menu.unavailable.as_ref().unwrap().contains("disconnected"));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_movies_decode_in_process() {
    use {rgpre::import::menu_movies::parse_menu_movies, std::path::Path};
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let ini = std::fs::read_to_string(install.root.join("MENU.INI")).unwrap();
    let definitions = parse_menu_movies(&ini).unwrap();
    assert!(!definitions.is_empty(), "no installed movie definitions");
    for index in 0..definitions.len() {
        let movie = prepare(&install.root, index)
            .unwrap_or_else(|error| panic!("movie {index}: {error:#}"));
        let last = movie.metadata.frames;
        let started = std::time::Instant::now();
        let frame = decode(&movie, last)
            .unwrap()
            .frames
            .into_inner()
            .unwrap()
            .recv();
        eprintln!(
            "{}: {last} frames, last frame decoded in {:?}",
            movie.metadata.definition.name,
            started.elapsed()
        );
        let (_, pixels, audio) = frame.unwrap().unwrap();
        assert_eq!(
            stretch(&pixels.indices, &pixels.palette).len(),
            640 * 480 * 4
        );
        assert_eq!(audio.is_some(), movie.metadata.has_audio);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_movie_delivery_does_not_rasterize_frames_before_selection() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let movie = prepare(&install.root, 0).unwrap();
    let receiver = decode(&movie, 1).unwrap().frames.into_inner().unwrap();
    for _ in 1..=45 {
        let (_, frame, _) = receiver.recv().unwrap().unwrap();
        assert_eq!(
            frame.indices.len(),
            640 * 240,
            "queued frames must retain indexed pixels until presentation selection"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_movie_catches_up_without_losing_frame_identity_or_seek_origin() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let movie = prepare(&install.root, 0).unwrap();
    for start in [1, 30] {
        let decoder = decode(&movie, start).unwrap();
        decoder.requested.store(45, Ordering::Relaxed);
        let receiver = decoder.frames.into_inner().unwrap();
        let mut found = false;
        let mut previous = start - 1;
        for _ in 0..4 {
            let (index, image, audio) = receiver.recv().unwrap().unwrap();
            assert!(index > previous);
            assert!(
                index <= 45,
                "delivery must not skip beyond the requested movie clock"
            );
            if previous == start - 1 {
                assert_eq!(
                    audio.unwrap().elapsed(),
                    Some(
                        Duration::from_micros(
                            u64::from(start - 1) * u64::from(movie.metadata.frame_micros)
                        )
                        .as_secs_f64()
                    )
                );
            }
            previous = index;
            if index == 45 {
                let expected = decode(&movie, 45)
                    .unwrap()
                    .frames
                    .into_inner()
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap()
                    .1;
                assert_eq!(
                    image, expected,
                    "catch-up must still decode every intervening delta"
                );
                found = true;
                break;
            }
        }
        assert!(
            found,
            "obsolete queued pictures must not create an unbounded video backlog"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_movie_starts_from_only_its_first_packet() {
    use std::io::Read;
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let started = std::time::Instant::now();
    let mut movie = prepare(&install.root, 0).unwrap();
    let (_, pixels, audio) = decode(&movie, 1)
        .unwrap()
        .frames
        .into_inner()
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    eprintln!(
        "installed INTRO request to first picture and audio block: {:?}",
        started.elapsed()
    );
    assert_eq!(
        stretch(&pixels.indices, &pixels.palette).len(),
        640 * 480 * 4
    );
    assert!(audio.is_some());
    drop(audio);
    let mut reader = movie.source.open().unwrap();
    let mut bytes = vec![0; 104];
    reader.read_exact(&mut bytes).unwrap();
    let size = cyrus_media::codec::Smk::header_size(&bytes)
        .unwrap()
        .unwrap();
    bytes.resize(size, 0);
    reader.read_exact(&mut bytes[104..]).unwrap();
    let codec = cyrus_media::codec::Smk::open_stream(&bytes).unwrap();
    bytes.resize(size + codec.packet_size().unwrap(), 0);
    reader.read_exact(&mut bytes[size..]).unwrap();
    drop(reader);
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game-config/movie-tests");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!("first-packet-{}.smk", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    movie.source = cyrus_assets::movie::MovieInput::File(path.clone());
    let (_, first, audio) = decode(&movie, 1)
        .unwrap()
        .frames
        .into_inner()
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    assert_eq!(first, pixels, "first picture requires later packets");
    assert!(audio.is_some());
    drop(audio);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn cinematic_tiled_raster_matches_independent_full_image_oracle() {
    let indices: Vec<u8> = (0..240)
        .flat_map(|y| (0..640).map(move |x| ((x * 17 + y * 13) & 255) as u8))
        .collect();
    let palette = std::array::from_fn(|i| [i as u8, (i * 3) as u8, (i * 7) as u8]);
    let pixels = stretch(&indices, &palette);
    // Synthetic public raster oracle: complete image, including padding,
    // tile overlaps, filter thresholds and the final populated column.
    let fingerprint = pixels
        .iter()
        .fold(14_695_981_039_346_656_037_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(1_099_511_628_211)
        });
    assert_eq!(pixels.len(), 640 * 480 * 4);
    assert_eq!(fingerprint, 0x6edc_009f_4bdd_c867);
    // A flat frame stays flat: no row is darker than its neighbour.
    let flat = stretch(&[7; 640 * 240], &palette);
    let row = |y: usize| &flat[(y * 640 + 8) * 4..(y * 640 + 248) * 4];
    assert!((1..479).all(|y| row(y) == row(1)));
}

#[test]
fn subtitle_breaks_at_first_space_after_column_35() {
    assert_eq!(
        subtitle_lines("01234567890123456789012345678901234 end, Cyrus."),
        ["01234567890123456789012345678901234", "end, Cyrus."]
    );
    assert_eq!(
        subtitle_lines("0123456789012345678901234567890123456789 end"),
        ["0123456789012345678901234567890123456789", "end"]
    );
}
#[test]
fn skip_points_are_forward_only_and_end_after_the_last() {
    let movie = MovieDefinition {
        name: "test".into(),
        keys: vec![10, 20],
        subtitles: vec![],
    };
    assert_eq!(skip_point(&movie, 1), Some(10));
    assert_eq!(skip_point(&movie, 10), Some(20));
    assert_eq!(skip_point(&movie, 20), None);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn subtitles_obey_frame_bounds_and_always_flag() {
    let font = rgpre::import::fnt::FntFile {
        chunk_order: vec![],
        header: rgpre::import::fnt::FntHeader {
            description_raw: [0; 32],
            description_text: String::new(),
            unknown_24: 0,
            has_rdat: 0,
            unknown_28: 0,
            unknown_2a: 0,
            unknown_2c: 0,
            max_width: 1,
            line_height: 2,
            character_start: 65,
            character_count: 1,
            unknown_36: 0,
            unknown_38: 0,
            has_palette: 0,
        },
        palette: rgpre::import::fnt::FntPalette {
            tag: *b"FPAL",
            colors: vec![[63, 62, 10]; 8],
        },
        glyphs: vec![rgpre::import::fnt::FntGlyph {
            enabled: 1,
            offset_left: 0,
            offset_top: 0,
            width: 1,
            height: 1,
            pixels: vec![7],
        }],
        rdat: None,
        trailing_padding: vec![],
    };
    let mut movie = MovieDefinition {
        name: "test".into(),
        keys: vec![],
        subtitles: vec![MovieSubtitle {
            always: false,
            start: 10,
            stop: 20,
            text: "A".into(),
        }],
    };
    let draw = |movie: &MovieDefinition, frame, enabled| {
        let mut pixels = [0, 0, 0, 255].repeat(640 * 480);
        paint_subtitles(
            &mut pixels,
            &cyrus_text::Font::from(&font),
            &[[253, 249, 43]; 256],
            movie,
            frame,
            enabled,
        );
        pixels
    };
    let offset = (468 * 640 + 319) * 4;
    assert_eq!(
        &draw(&movie, 10, true)[offset..offset + 4],
        &[178, 176, 30, 255]
    );
    assert!(
        draw(&movie, 9, true)
            .as_chunks::<4>()
            .0
            .iter()
            .all(|v| *v == [0, 0, 0, 255])
    );
    assert!(
        draw(&movie, 20, true)
            .as_chunks::<4>()
            .0
            .iter()
            .all(|v| *v == [0, 0, 0, 255])
    );
    assert!(
        draw(&movie, 10, false)
            .as_chunks::<4>()
            .0
            .iter()
            .all(|v| *v == [0, 0, 0, 255])
    );
    movie.subtitles[0].always = true;
    assert_eq!(
        &draw(&movie, 10, false)[offset..offset + 4],
        &[178, 176, 30, 255]
    );

    let mut font = font;
    font.header.character_start = 31;
    font.header.character_count = 35;
    font.header.max_width = 3;
    font.glyphs.resize(35, font.glyphs[0].clone());
    font.glyphs[1].pixels[0] = 0;
    font.glyphs[2].width = 3;
    font.glyphs[2].pixels = vec![0; 3];
    movie.subtitles[0].text = " A".into();
    let mut pixels = [0, 0, 0, 255].repeat(640 * 480);
    paint_subtitles(
        &mut pixels,
        &cyrus_text::Font::from(&font),
        &[[253, 249, 43]; 256],
        &movie,
        10,
        true,
    );
    let offset = (468 * 640 + 322) * 4;
    assert_eq!(&pixels[offset..offset + 4], &[178, 176, 30, 255]);
}
