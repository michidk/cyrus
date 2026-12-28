//! Tests for `music`.
use super::*;

#[test]
fn death_book_keeps_the_current_cd_track() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    let mut settings = SoundSettings::parse("");
    settings.music = true;
    world.insert_resource(settings);
    world.insert_resource(Assets::<AudioSource>::default());
    world.insert_resource(GameInstall {
        root: std::env::temp_dir().join("cyrus-absent-install"),
    });
    world.insert_resource(cyrus_script::script::DeathBookEntry { override_group: 74 });
    world.insert_resource(Music {
        track: Some(7),
        ..default()
    });
    world.run_system_once(start_menu_track).unwrap();
    let music = world.resource::<Music>();
    assert_eq!(music.track, Some(7));
    assert!(music.load.is_none());
    world.remove_resource::<cyrus_script::script::DeathBookEntry>();
    world.insert_resource(cyrus_script::script::LastGameEntry {
        save: cyrus_script::script::LastSaveSelection {
            slot: 17,
            description: "Example".into(),
        },
        override_group: 74,
        retained_book_context: 1,
    });
    world.run_system_once(start_menu_track).unwrap();
    assert_eq!(world.resource::<Music>().track, Some(7));
    assert!(world.resource::<Music>().load.is_none());
}

fn prepared_music(source: AudioSource, volume: i32, cinematic: bool) -> App {
    prepared_music_mode(
        source,
        volume,
        cinematic,
        cyrus_game::fidelity::Mode::Faithful,
    )
}

fn prepared_music_mode(
    source: AudioSource,
    volume: i32,
    cinematic: bool,
    mode: cyrus_game::fidelity::Mode,
) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::state::app::StatesPlugin,
    ))
    .init_state::<cyrus_game::AppState>()
    .init_resource::<CurrentScene>()
    .init_asset::<AudioSource>()
    .init_asset::<MusicTransport>()
    .insert_resource(GameInstall {
        root: std::env::temp_dir().join("cyrus-absent-install"),
    })
    .add_plugins(MusicPlugin);
    app.insert_resource(cyrus_game::fidelity::Fidelity {
        music: mode,
        ..default()
    });
    let mut settings = SoundSettings::parse("");
    settings.redbook_volume = volume;
    app.insert_resource(settings);
    if cinematic {
        app.world_mut().spawn(crate::CinematicAudio);
    }
    {
        let mut music = app.world_mut().resource_mut::<Music>();
        music.track = Some(2);
        music.load = Some(IoTaskPool::get().spawn(async move { Ok(source) }));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !app
        .world()
        .resource::<Music>()
        .load
        .as_ref()
        .unwrap()
        .is_finished()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "music preparation did not finish"
        );
        std::thread::yield_now();
    }
    app.update();
    assert!(app.world().resource::<Music>().load.is_none());
    app
}

#[test]
fn cd_data_noise_is_muted_in_both_modes_on_start_and_replay() {
    for mode in [
        cyrus_game::fidelity::Mode::Faithful,
        cyrus_game::fidelity::Mode::Modern,
    ] {
        let mut pcm = vec![7; 2352 * 3];
        for offset in [24, 2376] {
            pcm[offset..offset + 12]
                .copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
        }
        let source = AudioSource {
            bytes: cyrus_assets::audio::pcm_wav(
                rgpre::import::sfx::AudioType::Stereo16,
                44100,
                &pcm,
            )
            .unwrap()
            .into(),
        };
        let mut app = prepared_music_mode(source.clone(), 64, false, mode);
        for replay in [false, true] {
            if replay {
                let entity = app
                    .world_mut()
                    .query_filtered::<Entity, With<MusicPlayer>>()
                    .single(app.world())
                    .unwrap();
                app.world_mut().despawn(entity);
                app.world_mut()
                    .resource_mut::<NextState<cyrus_game::AppState>>()
                    .set(cyrus_game::AppState::InGame);
                app.update();
            }
            let player = app
                .world_mut()
                .query_filtered::<&AudioPlayer<MusicTransport>, With<MusicPlayer>>()
                .single(app.world())
                .unwrap();
            let actual = &app
                .world()
                .resource::<Assets<MusicTransport>>()
                .get(&player.0)
                .unwrap()
                .source()
                .bytes;
            assert_eq!(actual.len(), source.bytes.len());
            assert_eq!(&actual[..44], &source.bytes[..44]);
            assert!(
                actual[44..44 + 4728].iter().all(|byte| *byte == 0),
                "{mode:?}, replay={replay}"
            );
            assert_eq!(&actual[44 + 4728..], &source.bytes[44 + 4728..]);
            assert_eq!(
                app.world()
                    .resource::<Music>()
                    .source
                    .as_ref()
                    .unwrap()
                    .bytes,
                source.bytes
            );
        }
    }
}

#[test]
fn browser_world_request_stops_named_destination_before_publication() {
    for destination in ["1", "ROOM", "room"] {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(SceneRequest(destination.into()))
            .insert_resource(Music {
                track: Some(2),
                ..default()
            })
            .insert_resource(
                serde_json::from_value::<cyrus_assets::sound::MusicSettings>(
                    serde_json::json!({"enabled":true,"volume":64,
                        "world_tracks":{"1":3},"world_names":{"ROOM":1}}),
                )
                .unwrap(),
            )
            .add_systems(Update, stop_for_browser_world_entry);
        let old = app.world_mut().spawn(MusicPlayer).id();
        app.update();
        assert_eq!(
            app.world().resource::<Music>().track,
            None,
            "request {destination} kept the retiring track before world publication"
        );
        assert!(app.world().get_entity(old).is_err());
    }
}

#[test]
fn browser_world_request_preserves_same_and_unassigned_music() {
    for destination in ["ROOM", "OTHER", "unknown", "../ROOM"] {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(SceneRequest(destination.into()))
            .insert_resource(Music {
                track: Some(2),
                ..default()
            })
            .insert_resource(
                serde_json::from_value::<cyrus_assets::sound::MusicSettings>(
                    serde_json::json!({"enabled":true,"volume":64,
                        "world_tracks":{"1":2,"2":-1},"world_names":{"ROOM":1,"OTHER":2}}),
                )
                .unwrap(),
            )
            .add_systems(Update, stop_for_browser_world_entry);
        let old = app.world_mut().spawn(MusicPlayer).id();
        app.update();
        assert_eq!(app.world().resource::<Music>().track, Some(2));
        assert!(app.world().get_entity(old).is_ok());
    }
}

#[test]
fn pending_track_capture_does_not_poll_or_replace_the_load() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    let music = Music {
        track: Some(2),
        load: Some(IoTaskPool::get().spawn(std::future::pending())),
        ..Music::default()
    };
    assert!(music.is_preparing());
    assert!(
        music
            .snapshot(&[])
            .err()
            .unwrap()
            .to_string()
            .contains("preparation is in flight")
    );
    assert!(music.load.is_some());
    assert!(music.is_preparing());
    assert_eq!(music.track, Some(2));
}

#[test]
fn pending_world_track_settles_in_paused_gameplay_book() {
    let source = AudioSource {
        bytes: cyrus_assets::audio::pcm_wav(
            rgpre::import::sfx::AudioType::Stereo16,
            44100,
            &[0, 64, 0, 192],
        )
        .unwrap()
        .into(),
    };
    let mut app = prepared_music(source.clone(), 64, false);
    // Death-book entry retains the world's pending track instead of requesting menu music.
    app.insert_resource(cyrus_script::script::DeathBookEntry { override_group: 0 });
    {
        let mut music = app.world_mut().resource_mut::<Music>();
        music.load = Some(IoTaskPool::get().spawn(async move { Ok(source) }));
        music.world_selection = WorldSelection::AwaitingGameplay;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !app
        .world()
        .resource::<Music>()
        .load
        .as_ref()
        .unwrap()
        .is_finished()
    {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.world_mut()
        .resource_mut::<NextState<cyrus_game::AppState>>()
        .set(cyrus_game::AppState::Menu);
    app.update();
    assert!(app.world().resource::<Music>().is_preparing());
    let clock = cyrus_script::clock::SimulationClock::new(cyrus_assets::script::ClockSettings {
        normal_frame_rate: 12,
        min_frame_rate: 6,
        max_frame_rate: 300,
        use_smooth_fps: true,
        use_smooth_divisor: true,
    })
    .unwrap();
    let before = serde_json::to_value(clock.snapshot()).unwrap();
    app.insert_resource(cyrus_script::PausedGameplay {
        clock,
        active_cameras: Vec::new(),
    });
    app.update();
    assert!(
        !app.world().resource::<Music>().is_preparing(),
        "a paused gameplay book must allow pending CD preparation to finish"
    );
    assert_eq!(
        serde_json::to_value(
            app.world()
                .resource::<cyrus_script::PausedGameplay>()
                .clock
                .snapshot()
        )
        .unwrap(),
        before,
        "CD preparation advanced the paused gameplay clock"
    );
}

#[test]
fn production_music_preserves_linear_drive_gain_and_queued_pause() {
    use bevy::audio::{Decodable, PlaybackMode, PlaybackSettings};
    for (volume, cinematic, expected_gain) in [
        (0, false, 0.0),
        (64, false, 64.0 / 255.0),
        (200, false, 200.0 / 255.0),
        (64, true, 64.0 / 255.0),
    ] {
        let source = AudioSource {
            bytes: cyrus_assets::audio::pcm_wav(
                rgpre::import::sfx::AudioType::Stereo16,
                44100,
                &[0, 64, 0, 192],
            )
            .unwrap()
            .into(),
        };
        let mut app = prepared_music(source, volume, cinematic);
        let (player, settings) = app
            .world_mut()
            .query_filtered::<(&AudioPlayer<MusicTransport>, &PlaybackSettings), With<MusicPlayer>>(
            )
            .single(app.world())
            .unwrap();
        assert!(matches!(settings.mode, PlaybackMode::Despawn));
        assert_eq!(settings.paused, cinematic || volume == 0);
        assert_eq!(
            settings.volume.to_linear(),
            expected_gain,
            "engine volume {volume}"
        );
        eprintln!(
            "CD engine volume {volume}: published linear gain {expected_gain}, cinematic {cinematic}"
        );
        let transport = app
            .world()
            .resource::<Assets<MusicTransport>>()
            .get(&player.0)
            .unwrap();
        assert_eq!(transport.decoder().take(6).collect::<Vec<_>>(), [0.5, -0.5]);
        let music = app.world().resource::<Music>();
        let saved = music.snapshot(&[(transport, settings.paused)]).unwrap();
        let candidate = Music::from_snapshot(saved, Some(transport.source().clone())).unwrap();
        let (_, restored_settings) = candidate.playback.unwrap();
        assert_eq!(restored_settings.paused, cinematic || volume == 0);
        assert_eq!(candidate.music.gain, expected_gain);
    }
}

#[test]
fn completed_cd_stays_stopped_in_the_book_and_replays_when_the_world_resumes() {
    use bevy::audio::Decodable;
    let source = AudioSource {
        bytes: cyrus_assets::audio::pcm_wav(
            rgpre::import::sfx::AudioType::Stereo16,
            44100,
            &[0, 64, 0, 192],
        )
        .unwrap()
        .into(),
    };
    let mut app = prepared_music(source.clone(), 64, false);
    app.insert_resource(cyrus_script::script::DeathBookEntry { override_group: 74 });
    app.world_mut()
        .resource_mut::<NextState<cyrus_game::AppState>>()
        .set(cyrus_game::AppState::Menu);
    app.update();
    let (entity, player) = app
        .world_mut()
        .query_filtered::<(Entity, &AudioPlayer<MusicTransport>), With<MusicPlayer>>()
        .single(app.world())
        .unwrap();
    let transport = app
        .world()
        .resource::<Assets<MusicTransport>>()
        .get(&player.0)
        .unwrap();
    assert_eq!(transport.decoder().collect::<Vec<_>>(), [0.5, -0.5]);
    app.world_mut().despawn(entity);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(
        app.world_mut()
            .query::<&MusicPlayer>()
            .iter(app.world())
            .count(),
        0
    );
    let saved = app.world().resource::<Music>().snapshot(&[]).unwrap();
    assert_eq!(saved.track(), Some(2));
    assert!(saved.source_identity().is_some());
    let wrong_source = AudioSource {
        bytes: cyrus_assets::audio::pcm_wav(
            rgpre::import::sfx::AudioType::Stereo16,
            44100,
            &[0; 4],
        )
        .unwrap()
        .into(),
    };
    assert!(Music::from_snapshot(saved.clone(), Some(wrong_source)).is_err());
    let candidate = Music::from_snapshot(saved, Some(source)).unwrap();
    assert!(candidate.playback.is_none());
    app.insert_resource(candidate.music);
    app.update();
    assert_eq!(
        app.world_mut()
            .query::<&MusicPlayer>()
            .iter(app.world())
            .count(),
        0
    );
    let movie = app.world_mut().spawn(crate::CinematicAudio).id();
    app.world_mut()
        .resource_mut::<NextState<cyrus_game::AppState>>()
        .set(cyrus_game::AppState::InGame);
    app.update();
    assert_eq!(
        app.world_mut()
            .query::<&MusicPlayer>()
            .iter(app.world())
            .count(),
        0
    );
    app.world_mut().despawn(movie);
    app.update();
    let player = app
        .world_mut()
        .query_filtered::<&AudioPlayer<MusicTransport>, With<MusicPlayer>>()
        .single(app.world())
        .unwrap();
    let transport = app
        .world()
        .resource::<Assets<MusicTransport>>()
        .get(&player.0)
        .unwrap();
    assert_eq!(transport.decoder().collect::<Vec<_>>(), [0.5, -0.5]);
    app.update();
    assert_eq!(
        app.world_mut()
            .query::<&MusicPlayer>()
            .iter(app.world())
            .count(),
        1
    );
}

#[test]
fn installed_cd_track_reconstructs_through_the_production_headless_host() {
    use bevy::audio::{Decodable, PlaybackSettings};
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = GameInstall::locate(Some(&root)) else {
        eprintln!("skipped: no install (CD decoder replacement headless host)");
        return;
    };
    let source = AudioSource {
        bytes: read_track(&music_source(&install).unwrap(), 2)
            .unwrap()
            .into(),
    };
    let expected_source = muted(&source).unwrap_or_else(|| source.clone());
    let expected: Vec<_> = expected_source.decoder().skip(1023).take(1024).collect();
    assert_eq!(expected.len(), 1024);
    let mut app = prepared_music(source.clone(), 64, false);
    let (player, settings) = app
        .world_mut()
        .query_filtered::<(&AudioPlayer<MusicTransport>, &PlaybackSettings), With<MusicPlayer>>()
        .single(app.world())
        .unwrap();
    let transport = app
        .world()
        .resource::<Assets<MusicTransport>>()
        .get(&player.0)
        .unwrap();
    let mut live = transport.decoder();
    assert_eq!(live.by_ref().take(1023).count(), 1023);
    let saved = app
        .world()
        .resource::<Music>()
        .snapshot(&[(transport, settings.paused)])
        .unwrap();
    let saved: MusicSnapshot =
        serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    let candidate = Music::from_snapshot(saved, Some(source)).unwrap();
    let (restored, settings) = candidate.playback.unwrap();
    assert!(!settings.paused);
    assert_eq!(restored.decoder().take(1024).collect::<Vec<_>>(), expected);
    assert_eq!(live.take(1024).collect::<Vec<_>>(), expected);
}

#[test]
fn music_updates_while_the_install_picker_is_open() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .insert_state(cyrus_game::AppState::SelectingInstall)
        .init_resource::<CurrentScene>()
        .add_plugins(MusicPlugin);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<Music>().track, None);
    assert!(app.world().resource::<Music>().load.is_none());
    app.insert_resource(GameInstall {
        root: std::env::temp_dir().join("cyrus-absent-install"),
    });
    app.insert_resource(cyrus_script::script::CreditsPlaying);
    app.update();
    app.world_mut().resource_mut::<Music>().track = Some(2);
    app.world_mut().spawn(MusicPlayer);
    app.world_mut()
        .remove_resource::<cyrus_script::script::CreditsPlaying>();
    app.update();
    assert_eq!(app.world().resource::<Music>().track, Some(2));
    assert!(
        app.world_mut()
            .query::<&MusicPlayer>()
            .iter(app.world())
            .next()
            .is_none()
    );
}

#[test]
fn startup_waits_for_sound_settings_then_applies_volume() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<cyrus_game::AppState>()
        .init_resource::<CurrentScene>()
        .insert_resource(GameInstall {
            root: std::env::temp_dir().join("cyrus-absent-install"),
        })
        .add_plugins(MusicPlugin);
    app.update();
    assert_eq!(app.world().resource::<Music>().gain, 1.0);
    let mut settings = SoundSettings::parse("");
    settings.redbook_volume = 64;
    app.insert_resource(settings);
    app.update();
    assert_eq!(app.world().resource::<Music>().gain, 64.0 / 255.0);
}

#[test]
fn stopping_ends_the_playing_track_and_forgets_it() {
    let mut app = App::new();
    app.init_resource::<Music>().add_systems(
        Update,
        |mut commands: Commands,
         mut music: ResMut<Music>,
         playing: Query<Entity, With<MusicPlayer>>| {
            stop_track(&mut commands, &mut music, &playing)
        },
    );
    app.world_mut().resource_mut::<Music>().track = Some(2);
    app.world_mut().spawn(MusicPlayer);
    app.update();
    assert_eq!(app.world().resource::<Music>().track, None);
    assert!(
        app.world_mut()
            .query::<&MusicPlayer>()
            .iter(app.world())
            .next()
            .is_none()
    );
}

#[test]
fn redbook_volume_clamps_then_halves_before_the_drive_call() {
    for (volume, channel) in [
        (-1, 0),
        (0, 0),
        (1, 0),
        (64, 64),
        (127, 126),
        (128, 128),
        (200, 200),
        (255, 254),
        (256, 254),
    ] {
        assert_eq!(redbook_gain(volume), channel as f32 / 255.0);
    }
}
