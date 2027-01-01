//! Tests for `menu`.
use super::*;

#[test]
fn saved_load_waits_for_the_picture_camera_and_dispatches_once() {
    let mut menu = MenuState {
        motion: Some(BookMotion::settled([9, 9, 0, 9, 9])),
        gameplay_thumbnail: Some(vec![1, 2, 3]),
        selected: Some(0),
        slots: vec![crate::SaveSlot {
            source: crate::SaveSlotSource::Native,
            slot: 17,
            description: "Selected save".into(),
            revision: "selected-revision".into(),
            modified_ms: 0,
            thumbnail: Some(vec![4, 5, 6]),
        }],
        ..default()
    };
    menu.slot_rows.insert(0, 0);
    let mut host = crate::SaveLoadHost::default();
    let mut next = NextState::Unchanged;
    assert!(
        menu.begin_exit(BookExitAction::Load(crate::SaveLoadRequest::Load {
            slot: 17,
            revision: "selected-revision".into(),
        }))
    );
    assert_eq!(menu.main_thumbnail(), Some(&vec![4, 5, 6]));
    menu.unavailable = Some(crate::ORIGINAL_IMPORT_LIMITATION.into());
    assert!(menu.visible_notice().is_empty());
    menu.unavailable = Some("actual load error".into());
    assert_eq!(menu.visible_notice(), "actual load error");
    menu.unavailable = Some(crate::ORIGINAL_IMPORT_LIMITATION.into());
    for _ in 0..6 {
        menu.advance_exit(&mut host, &mut next);
        assert!(host.take_request().is_none());
        assert!(!host.busy());
        menu.motion.as_mut().unwrap().tick(|_| {});
    }
    assert_eq!(
        menu.motion.as_ref().unwrap().pose.camera,
        [-4., -100., 240.]
    );
    menu.advance_exit(&mut host, &mut next);
    assert!(
        matches!(host.take_request(), Some(crate::SaveLoadRequest::Load {
        slot: 17, revision,
    }) if revision == "selected-revision")
    );
    assert!(host.busy());
    menu.advance_exit(&mut host, &mut next);
    assert!(host.take_request().is_none());
    assert!(matches!(next, NextState::Unchanged));
    menu.cancel_exit();
    assert!(menu.exit.is_none());
    assert_eq!(menu.visible_notice(), crate::ORIGINAL_IMPORT_LIMITATION);
    assert_eq!(menu.main_thumbnail(), Some(&vec![1, 2, 3]));
    assert_eq!(menu.motion.as_ref().unwrap().pose.camera, [0.; 3]);
}

#[test]
fn continue_waits_for_the_picture_camera_before_resuming() {
    let mut menu = MenuState {
        motion: Some(BookMotion::settled([9, 9, 0, 9, 9])),
        ..default()
    };
    let mut host = crate::SaveLoadHost::default();
    let mut next = NextState::Unchanged;
    assert!(menu.begin_exit(BookExitAction::Resume));
    menu.advance_exit(&mut host, &mut next);
    assert!(matches!(next, NextState::Unchanged));
    while menu.motion.as_mut().unwrap().tick(|_| {}) {}
    menu.advance_exit(&mut host, &mut next);
    assert!(matches!(next, NextState::Pending(AppState::InGame)));
    assert!(!host.busy());
}

#[test]
fn diagnostic_notice_replaces_previous_error_without_loading_installed_fonts() {
    let mut world = World::new();
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    notice(&mut commands, "first error".into());
    notice(&mut commands, "replacement error".into());
    queue.apply(&mut world);
    let mut query = world.query_filtered::<(&Text, &Visibility), With<MenuNotice>>();
    let notices = query.iter(&world).collect::<Vec<_>>();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].0.0, "replacement error");
    assert_eq!(*notices[0].1, Visibility::Hidden);
}

#[test]
fn diagnostic_details_remain_complete_and_fit_small_and_large_viewports() {
    use cyrus_app::bevy_egui::egui;
    let message = format!(
        "Save import rejected: {}\n{}",
        "長いパス/".repeat(80),
        "details\n".repeat(100)
    );
    let context = egui::Context::default();
    for size in [egui::vec2(1280., 720.), egui::vec2(320., 240.)] {
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut copy_position = None;
        for _ in 0..3 {
            context.begin_pass(egui::RawInput {
                screen_rect: Some(viewport),
                ..default()
            });
            draw_diagnostic(&context, &message, "Configured log folder: custom-logs");
            let mut output = context.end_pass();
            output.textures_delta.clear();
            assert!(!output.shapes.is_empty());
            copy_position = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.job.text == "Copy details" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            });
        }
        let bounds = context.memory(|memory| {
            memory
                .area_rect(egui::Id::new("cyrus-diagnostic-notice"))
                .unwrap()
        });
        assert!(
            viewport.contains_rect(bounds),
            "{bounds:?} outside {viewport:?}"
        );
        assert!(bounds.height() < size.y * 0.8, "{bounds:?}");
        let position =
            copy_position.expect("copy control remains visible outside scrolling details");
        for pressed in [true, false] {
            context.begin_pass(egui::RawInput {
                screen_rect: Some(viewport),
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: default(),
                    },
                ],
                ..default()
            });
            draw_diagnostic(&context, &message, "Configured log folder: custom-logs");
            let mut output = context.end_pass();
            output.textures_delta.clear();
            if !pressed {
                assert!(output.platform_output.commands.iter().any(|command| {
                    matches!(command, egui::OutputCommand::CopyText(text)
                        if text == &format!("{message}\n\nConfigured log folder: custom-logs"))
                }));
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn observed_new_game_entry_binds_installed_destination_and_expires_on_reload() {
    let Ok(install) = cyrus_assets::install::GameInstall::locate(None) else {
        eprintln!("skipped: no install (New Game entry provenance)");
        return;
    };
    let cache = tempfile::tempdir().unwrap();
    cyrus_assets::startup::export_menu(&install, cache.path()).unwrap();
    let book: MenuAsset =
        serde_json::from_slice(&std::fs::read(cache.path().join("menu/book.menu")).unwrap())
            .unwrap();
    for route in [
        NewGameRoute::RetailIntroduction,
        NewGameRoute::SkippedIntroduction,
    ] {
        let mut world = World::new();
        world.init_resource::<MenuState>();
        let mut images = Assets::<Image>::default();
        let mut next = NextState::default();
        let mut random = cyrus_game::random::EngineRandom::default();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        begin_world_entry(
            &mut Commands::new(&mut queue, &world),
            &mut images,
            &mut next,
            &book,
            route,
            &mut random,
        );
        queue.apply(&mut world);
        // Book cleanup retires MenuState when the Introduction hands off to Loading.
        world.remove_resource::<MenuState>();
        let entry = *world.resource::<NewGameEntry>();
        assert_eq!(
            entry,
            NewGameEntry {
                route,
                world: book.new_game.world,
                marker: book.new_game.marker as usize
            }
        );
        assert_eq!(
            world.resource::<cyrus_world::lifecycle::SceneRequest>().0,
            book.new_game.world.to_string()
        );
        let marker = world.resource::<cyrus_script::player::placement::MarkerEntry>();
        assert_eq!(marker.marker, entry.marker);
        assert_eq!(
            marker.heading,
            match route {
                NewGameRoute::RetailIntroduction => 1024,
                NewGameRoute::SkippedIntroduction => 0,
            }
        );
        begin_world_loading(
            &mut Commands::new(&mut queue, &world),
            &mut images,
            &mut next,
            &book,
            WorldLoadingBackground::Artwork {
                world: book.new_game.world,
                pictures: &book.new_game.loading,
            },
            &mut random,
        );
        queue.apply(&mut world);
        assert!(
            !world.contains_resource::<NewGameEntry>(),
            "same-world reload must expire provenance"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_settings_input_emits_adjustment_cues_only_for_saved_changes() {
    use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
    struct Store(bool);
    impl PreferenceStore for Store {
        fn load(&self, _: PreferenceKey) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
        fn save(&self, _: PreferenceKey, _: &str) -> anyhow::Result<()> {
            anyhow::ensure!(!self.0, "test write failure");
            Ok(())
        }
    }
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = cyrus_assets::install::GameInstall::open(&root) else {
        eprintln!("skipped: no install (settings activation feedback)");
        return;
    };
    let cache = std::env::temp_dir().join(format!("cyrus-setting-feedback-{}", std::process::id()));
    cyrus_assets::startup::export_menu(&install, &cache).unwrap();
    let book: MenuAsset =
        serde_json::from_slice(&std::fs::read(cache.join("menu/book.menu")).unwrap()).unwrap();
    for (page, action, key, initial, expected, fail) in [
        (5, 504, KeyCode::Enter, 0, 1, false),
        (5, 505, KeyCode::Enter, 1, 0, false),
        (6, 603, KeyCode::Enter, 0, 1, false),
        (6, 603, KeyCode::Enter, 0, 0, true),
        (6, 601, KeyCode::ArrowRight, 19, 20, false),
        (6, 601, KeyCode::ArrowRight, 20, 20, false),
        (6, 601, KeyCode::ArrowLeft, 1, 0, false),
        (6, 601, KeyCode::ArrowLeft, 0, 0, false),
        (6, 602, KeyCode::ArrowRight, 19, 20, false),
        (6, 602, KeyCode::ArrowLeft, 1, 0, false),
        (6, 602, KeyCode::ArrowRight, 19, 19, true),
    ] {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::state::app::StatesPlugin,
        ))
        .init_state::<AppState>()
        .init_asset::<MenuAsset>()
        .init_asset::<Image>()
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(Preferences::new(Store(fail)))
        .init_resource::<cyrus_script::player::input::PlayerBindings>()
        .add_message::<AppExit>()
        .add_message::<SoundCue>()
        .init_resource::<crate::SaveLoadHost>()
        .init_resource::<LaunchRequest>()
        .init_resource::<cyrus_game::random::EngineRandom>()
        .insert_resource(SimulationClock::new(book.clock).unwrap())
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(60),
        ))
        .add_systems(Update, drive);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<MenuAsset>>()
            .add(serde_json::from_slice::<MenuAsset>(&serde_json::to_vec(&book).unwrap()).unwrap());
        app.insert_resource(MenuState {
            asset: handle,
            context: MenuContext::InGame,
            entry_page: page.into(),
            ..default()
        });
        for _ in 0..12 {
            app.update();
            let mut host = app.world_mut().resource_mut::<crate::SaveLoadHost>();
            if let Some(request) = host.take_request() {
                assert!(matches!(request, crate::SaveLoadRequest::List));
                host.finish(Ok(serde_json::json!({"slots": []})));
            }
        }
        let old = {
            let mut menu = app.world_mut().resource_mut::<MenuState>();
            assert!(menu.ready, "{:?}", menu.unavailable);
            menu.selected = menu
                .entries
                .iter()
                .position(|entry| entry.action == MenuAction::from(action));
            assert!(menu.selected.is_some());
            menu.preferences
                .as_mut()
                .unwrap()
                .values
                .insert(action, initial);
            initial
        };
        app.world_mut().resource_mut::<Messages<SoundCue>>().clear();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        assert_eq!(
            app.world()
                .resource::<MenuState>()
                .preferences
                .as_ref()
                .unwrap()
                .values[&action],
            expected
        );
        let cues: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<SoundCue>>()
            .drain()
            .collect();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        app.update();
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Pending(AppState::InGame)
        ));
        assert_eq!(
            cues.len(),
            usize::from(expected != old),
            "action {action}, {key:?}, initial {initial}: feedback must follow a saved change"
        );
        if expected == old {
            assert!(
                app.world()
                    .resource::<Preferences>()
                    .menu()
                    .as_ref()
                    .unwrap()
                    .is_none()
            );
            continue;
        }
        let saved = app
            .world()
            .resource::<Preferences>()
            .menu()
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(saved.overrides, Some([action].into()));
        let mut audio =
            cyrus_assets::sound::SoundSettings::parse("[system]\nvolume=255\nredbook_volume=200");
        audio.apply_menu(saved);
        assert_eq!(
            audio.master_volume,
            if action == 601 {
                cyrus_assets::sound::slider_volume(expected)
            } else {
                255
            }
        );
        assert_eq!(
            audio.redbook_volume,
            if action == 602 {
                cyrus_assets::sound::slider_volume(expected)
            } else {
                200
            }
        );
        assert!(matches!(
            cues[0],
            SoundCue::Flat {
                effect: 13,
                volume: 0,
                rate_offset_hz: 0
            }
        ));
    }
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn default_book_waits_and_explicit_new_game_shortcut_runs() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    world.init_resource::<Messages<MovieRequest>>();
    world.init_resource::<cyrus_script::script::ScriptActors>();
    world.init_resource::<Messages<cyrus_audio::sound::SoundRequest>>();
    world.insert_resource(super::super::StartupPresentation::without_splash());
    world.insert_resource(MenuState {
        motion: Some(BookMotion::opening([1; 5])),
        ..default()
    });
    world.insert_resource(LaunchRequest::default());
    world.run_system_once(launch).unwrap();
    assert_eq!(world.resource::<LaunchRequest>().action, None);
    assert!(
        world
            .resource_mut::<Messages<MovieRequest>>()
            .drain()
            .next()
            .is_none()
    );
    world.insert_resource(LaunchRequest::new(true, None, false));
    world.run_system_once(launch).unwrap();
    assert!(matches!(
        world
            .resource_mut::<Messages<MovieRequest>>()
            .drain()
            .next(),
        Some(MovieRequest::NewGame)
    ));
}

#[test]
fn launch_request_runs_once_and_only_when_the_startup_book_is_open() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    world.init_resource::<Messages<MovieRequest>>();
    world.insert_resource(LaunchRequest::new(false, Some(3), false));
    world.init_resource::<MenuState>();
    world.run_system_once(launch).unwrap();
    assert_eq!(
        world.resource::<LaunchRequest>().action,
        Some(LaunchAction::Movie(3))
    );
    world.resource_mut::<MenuState>().motion = Some(BookMotion::opening([1; 5]));
    world.run_system_once(launch).unwrap();
    world.run_system_once(launch).unwrap();
    assert_eq!(world.resource::<LaunchRequest>().action, None);
    let movies: Vec<_> = world
        .resource_mut::<Messages<MovieRequest>>()
        .drain()
        .collect();
    assert!(matches!(movies.as_slice(), [MovieRequest::Menu(3)]));
    assert_eq!(
        LaunchRequest::new(true, None, true).action,
        Some(LaunchAction::NewGame)
    );
}

#[test]
fn restored_entry_does_not_resume_the_replaced_menu_clock() {
    let mut clock = SimulationClock::new(cyrus_assets::script::ClockSettings {
        normal_frame_rate: 24,
        min_frame_rate: 6,
        max_frame_rate: 300,
        use_smooth_fps: false,
        use_smooth_divisor: false,
    })
    .unwrap();
    let checkpoint = clock.checkpoint();
    clock.advance(18);
    let expected = serde_json::to_value(clock.snapshot()).unwrap();
    let mut app = App::new();
    app.insert_resource(clock)
        .insert_resource(Time::<Real>::default())
        .insert_resource(cyrus_game::RestoredSessionEntry)
        .insert_resource(MenuState {
            timing: Some(MenuTiming {
                checkpoint,
                last_tick: 18,
            }),
            ..default()
        })
        .add_systems(Update, cleanup);
    app.update();
    assert!(!app.world().contains_resource::<MenuState>());
    assert_eq!(
        serde_json::to_value(app.world().resource::<SimulationClock>().snapshot()).unwrap(),
        expected
    );
}

#[test]
fn menu_exit_restores_saved_clock_without_resetting_menu_warmup_or_last_step() {
    let mut clock = SimulationClock::new(cyrus_assets::script::ClockSettings {
        normal_frame_rate: 24,
        min_frame_rate: 6,
        max_frame_rate: 300,
        use_smooth_fps: false,
        use_smooth_divisor: false,
    })
    .unwrap();
    let checkpoint = clock.checkpoint();
    let menu_step = clock.advance(18);
    let mut time = Time::<Real>::default();
    time.advance_by(std::time::Duration::from_secs(10));
    let sample = bios_tick(time.elapsed());
    let mut app = App::new();
    app.insert_resource(clock)
        .insert_resource(time)
        .insert_resource(MenuState {
            timing: Some(MenuTiming {
                checkpoint,
                last_tick: 18,
            }),
            ..default()
        })
        .add_systems(Update, cleanup);
    app.update();
    assert!(!app.world().contains_resource::<MenuState>());
    let mut clock = app.world_mut().resource_mut::<SimulationClock>();
    assert_eq!(clock.step(), menu_step);
    for _ in 0..11 {
        assert_eq!(clock.advance(sample).nominal_ticks, 1);
    }
    assert_eq!(clock.advance(sample).frame_scale, 512);
}

#[cfg(not(target_arch = "wasm32"))]
fn assert_original_keyboard_request(app: &mut App, row: usize) {
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Err("load rejected".into()));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Ok(serde_json::json!({"slots": [{
            "source": {"type":"original", "world_id":15},
            "slot": 2, "description":"Original harbour", "revision":""
        }]})));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    app.world_mut().resource_mut::<MenuState>().selected = Some(row);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    for _ in 0..100 {
        app.update();
    }
    assert!(matches!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request(),
        Some(crate::SaveLoadRequest::ImportOriginal {
            slot: 2,
            world_id: 15
        })
    ));
    assert_eq!(
        app.world().resource::<MenuState>().unavailable.as_deref(),
        Some(crate::ORIGINAL_IMPORT_LIMITATION)
    );
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Err("original load rejected".into()));
    app.update();
    // Restore the native row for the remainder of the deletion test.
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Ok(serde_json::json!({"slots": [{
            "slot":17, "description":"Harbour save", "revision":"harbour-r1"
        }]})));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .start(crate::SaveLoadRequest::List)
        .unwrap();
    // Model the host taking the refresh before the caller supplies its result.
    // Otherwise this stale request is mistaken for a dialog-owned operation.
    assert!(matches!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request(),
        Some(crate::SaveLoadRequest::List)
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reopened_slot_page_refreshes_after_previous_load_completion() {
    let Ok(install) = cyrus_assets::install::GameInstall::locate(None) else {
        eprintln!("skipped: no install (reopened save/load book)");
        return;
    };
    let cache = tempfile::tempdir().unwrap();
    cyrus_assets::startup::export_menu(&install, cache.path()).unwrap();
    let book: MenuAsset =
        serde_json::from_slice(&std::fs::read(cache.path().join("menu/book.menu")).unwrap())
            .unwrap();
    for (entry_page, completed_before_entry, load_error) in [
        (MenuPageId::Main, true, None),
        (MenuPageId::Main, false, None),
        (MenuPageId::Load, true, None),
        (MenuPageId::Load, false, None),
        (
            MenuPageId::Load,
            true,
            Some("Original import rejected: unsupported owner"),
        ),
        (
            MenuPageId::Load,
            false,
            Some("Original import rejected: unsupported owner"),
        ),
    ] {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::state::app::StatesPlugin,
        ))
        .init_state::<AppState>()
        .init_asset::<MenuAsset>()
        .init_asset::<Image>()
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<cyrus_game::preferences::Preferences>()
        .init_resource::<cyrus_script::player::input::PlayerBindings>()
        .add_message::<AppExit>()
        .add_message::<SoundCue>()
        .init_resource::<crate::SaveLoadHost>()
        .init_resource::<LaunchRequest>()
        .init_resource::<cyrus_game::random::EngineRandom>()
        .insert_resource(SimulationClock::new(book.clock).unwrap())
        .add_systems(Update, drive);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<MenuAsset>>()
            .add(serde_json::from_slice::<MenuAsset>(&serde_json::to_vec(&book).unwrap()).unwrap());
        app.insert_resource(MenuState {
            asset: handle,
            context: MenuContext::InGame,
            entry_page,
            ..default()
        });
        {
            let mut host = app.world_mut().resource_mut::<crate::SaveLoadHost>();
            host.start(crate::SaveLoadRequest::ImportOriginal {
                slot: 4,
                world_id: 8,
            })
            .unwrap();
            assert!(host.take_request().is_some());
            if completed_before_entry {
                host.finish(load_error.map_or_else(
                    || Ok(serde_json::json!({"committed": true})),
                    |error| Err(error.into()),
                ));
            }
        }
        app.update();
        if !completed_before_entry {
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .finish(load_error.map_or_else(
                    || Ok(serde_json::json!({"committed": true})),
                    |error| Err(error.into()),
                ));
            app.update();
        }
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::List)
        ));
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"slots": [{
                "source": {"type": "original", "world_id": 8},
                "slot": 4, "description": "Restored save", "revision": ""
            }]})));
        app.update();
        let menu = app.world().resource::<MenuState>();
        assert_eq!(menu.page, entry_page);
        assert_eq!(menu.slots.len(), 1);
        assert_eq!(
            menu.unavailable,
            load_error
                .map(str::to_owned)
                .or_else(|| menu.persistence_error.clone())
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_death_book_restricts_resume_and_never_loads_a_fresh_world() {
    use cyrus_assets::install::GameInstall;
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
        });
    let Ok(install) = GameInstall::open(&root) else {
        eprintln!("skipped: no install (death book)");
        return;
    };
    let cache = std::env::temp_dir().join(format!("cyrus-death-book-{}", std::process::id()));
    cyrus_assets::startup::export_menu(&install, &cache).unwrap();
    let book: MenuAsset =
        serde_json::from_slice(&std::fs::read(cache.join("menu/book.menu")).unwrap()).unwrap();
    let clock = SimulationClock::new(book.clock).unwrap();
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::state::app::StatesPlugin,
    ))
    .init_state::<AppState>()
    .init_asset::<MenuAsset>()
    .init_asset::<Image>()
    .init_asset::<Font>()
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<cyrus_game::preferences::Preferences>()
    .init_resource::<cyrus_script::player::input::PlayerBindings>()
    .add_message::<AppExit>()
    .add_message::<SoundCue>()
    .init_resource::<crate::SaveLoadHost>()
    .init_resource::<LaunchRequest>()
    .init_resource::<cyrus_game::random::EngineRandom>()
    .insert_resource(clock)
    .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(60),
    ))
    .add_systems(Update, drive);
    let handle = app
        .world_mut()
        .resource_mut::<Assets<MenuAsset>>()
        .add(book);
    app.insert_resource(super::super::StartupPresentation {
        menu: handle,
        ..default()
    });
    app.insert_resource(cyrus_script::script::DeathBookEntry { override_group: 74 });
    bevy::ecs::system::RunSystemOnce::run_system_once(app.world_mut(), setup).unwrap();
    for _ in 0..12 {
        app.update();
        let mut host = app.world_mut().resource_mut::<crate::SaveLoadHost>();
        if let Some(request) = host.take_request() {
            assert!(matches!(request, crate::SaveLoadRequest::List));
            host.finish(Ok(serde_json::json!({"slots": []})));
        }
    }
    let menu = app.world().resource::<MenuState>();
    assert!(menu.ready, "{:?}", menu.unavailable);
    assert!(menu.entries[0].grayed);
    assert!(menu.entries[5].grayed);
    assert_ne!(menu.selected, Some(0));
    assert_ne!(menu.selected, Some(5));
    // An installed but unsupported action keeps its label and reports unavailability.
    let selected = menu.selected.unwrap();
    let installed = menu.entries[selected].clone();
    app.world_mut().resource_mut::<MenuState>().entries[selected].action =
        MenuAction::Unavailable(999);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    assert_eq!(
        app.world().resource::<MenuState>().unavailable.as_deref(),
        Some(format!("{} is not implemented yet.", installed.text).as_str())
    );
    assert!(matches!(
        app.world().resource::<NextState<AppState>>(),
        NextState::Unchanged
    ));
    app.world_mut().resource_mut::<MenuState>().entries[selected] = installed;
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Escape);
    app.update();
    assert!(matches!(
        app.world().resource::<NextState<AppState>>(),
        NextState::Unchanged
    ));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    let load = app
        .world()
        .resource::<MenuState>()
        .entries
        .iter()
        .position(|entry| entry.action == MenuAction::Load)
        .unwrap();
    app.world_mut().resource_mut::<MenuState>().selected = Some(load);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    assert_eq!(app.world().resource::<MenuState>().page, MenuPageId::Load);
    assert!(matches!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request(),
        Some(crate::SaveLoadRequest::List)
    ));
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Ok(serde_json::json!({"slots": [{
            "slot": 17, "description": "Harbour save", "revision": "harbour-r1"
        }]})));
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    for _ in 0..100 {
        app.update();
    }
    let row = app
        .world()
        .resource::<MenuState>()
        .entries
        .iter()
        .position(|entry| entry.action == MenuAction::LoadSlot && entry.eligible())
        .unwrap();
    app.world_mut().resource_mut::<MenuState>().selected = Some(row);
    let restored_pose = app
        .world()
        .resource::<MenuState>()
        .motion
        .as_ref()
        .unwrap()
        .pose
        .clone();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    assert!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request()
            .is_none()
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    for _ in 0..100 {
        app.update();
    }
    assert!(matches!(
        app.world_mut().resource_mut::<crate::SaveLoadHost>().take_request(),
        Some(crate::SaveLoadRequest::Load { slot: 17, revision }) if revision == "harbour-r1"
    ));
    assert_original_keyboard_request(&mut app, row);
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Err("save slot 17 changed; refresh the save list".into()));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    assert_eq!(app.world().resource::<MenuState>().page, MenuPageId::Load);
    assert!(app.world().resource::<MenuState>().exit.is_none());
    assert_eq!(
        app.world()
            .resource::<MenuState>()
            .motion
            .as_ref()
            .unwrap()
            .pose
            .camera,
        restored_pose.camera
    );
    assert_eq!(
        app.world().resource::<MenuState>().unavailable.as_deref(),
        Some("save slot 17 changed; refresh the save list")
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Delete);
    app.update();
    assert!(
        app.world()
            .resource::<MenuState>()
            .delete_confirmation
            .is_some()
    );
    assert!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request()
            .is_none()
    );
    let down = app
        .world()
        .resource::<MenuState>()
        .preferences
        .as_ref()
        .unwrap()
        .bindings[1];
    let Ok(Input::Key(down)) = Input::try_from(down) else {
        panic!("installed back binding {down} is not a key");
    };
    let down = down.key();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(down);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    assert!(
        app.world()
            .resource::<MenuState>()
            .delete_confirmation
            .is_none()
    );
    assert!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request()
            .is_none()
    );
    assert_eq!(app.world().resource::<MenuState>().slots.len(), 1);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Delete);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    // The dialog keeps ownership until the confirmation key is released.
    assert!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request()
            .is_none()
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    assert!(matches!(
        app.world_mut().resource_mut::<crate::SaveLoadHost>().take_request(),
        Some(crate::SaveLoadRequest::Delete { slot: 17, revision }) if revision == "harbour-r1"
    ));
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Ok(serde_json::json!({"deleted":17})));
    app.update();
    assert!(matches!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request(),
        Some(crate::SaveLoadRequest::List)
    ));
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Ok(serde_json::json!({"slots":[]})));
    app.update();
    assert!(
        app.world()
            .resource::<MenuState>()
            .entries
            .iter()
            .filter(|entry| entry.action == MenuAction::LoadSlot)
            .all(|entry| !entry.eligible() && entry.text.is_empty())
    );
    app.world_mut()
        .resource_scope(|world, mut menu: Mut<MenuState>| {
            let books = world.resource::<Assets<MenuAsset>>();
            let handle = menu.asset.clone();
            menu.open(books.get(&handle).unwrap(), MenuPageId::Main);
            while menu.motion.as_ref().is_some_and(BookMotion::busy) {
                menu.motion.as_mut().unwrap().tick(|_| {});
            }
        });
    assert!(
        !app.world()
            .contains_resource::<cyrus_world::lifecycle::SceneRequest>()
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    let quit = app
        .world()
        .resource::<MenuState>()
        .entries
        .iter()
        .position(|entry| entry.action == MenuAction::Quit)
        .unwrap();
    app.world_mut().resource_mut::<MenuState>().selected = Some(quit);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    // The death override removes the automatic save before Quit proceeds.
    assert!(matches!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request(),
        Some(crate::SaveLoadRequest::DiscardAutoSave)
    ));
    assert!(app.world().resource::<MenuState>().quit_pending);
    assert!(!app.world().resource::<MenuState>().closing);
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Err("disk full".into()));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    // The session adapter publishes the terminal result after the menu drive system.
    app.update();
    let menu = app.world().resource::<MenuState>();
    assert_eq!(menu.unavailable.as_deref(), Some("disk full"));
    assert!(!menu.quit_pending && !menu.closing);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_scope(|world, mut menu: Mut<MenuState>| {
            menu.main_disabled = [false; 2];
            menu.entries.clear();
            let books = world.resource::<Assets<MenuAsset>>();
            let handle = menu.asset.clone();
            menu.open(books.get(&handle).unwrap(), MenuPageId::Main);
        });
    assert!(!app.world().resource::<MenuState>().entries[5].grayed);
    let save = app
        .world()
        .resource::<MenuState>()
        .entries
        .iter()
        .position(|entry| entry.action == MenuAction::Save)
        .unwrap();
    app.world_mut().resource_mut::<MenuState>().selected = Some(save);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    assert_eq!(app.world().resource::<MenuState>().page, MenuPageId::Save);
    assert!(matches!(
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .take_request(),
        Some(crate::SaveLoadRequest::List)
    ));
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Ok(serde_json::json!({"slots":[
            {"slot":0,"description":"Quick","revision":"q0"},
            {"slot":17,"description":"Mixed case","revision":"r17"}
        ]})));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    for _ in 0..100 {
        app.update();
    }
    let existing = app
        .world()
        .resource::<MenuState>()
        .entries
        .iter()
        .position(|entry| entry.action == MenuAction::SaveSlot && entry.eligible())
        .unwrap();
    assert_eq!(
        app.world().resource::<MenuState>().entries[existing].text,
        "Mixed case"
    );
    app.world_mut().resource_mut::<MenuState>().selected = Some(existing);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    assert_eq!(
        app.world()
            .resource::<MenuState>()
            .description_editor
            .as_ref()
            .unwrap()
            .text,
        "Mixed case"
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();
    assert!(
        matches!(app.world_mut().resource_mut::<crate::SaveLoadHost>().take_request(), Some(crate::SaveLoadRequest::Overwrite { slot:17, revision, description }) if revision == "r17" && description == "Mixed case")
    );
    app.world_mut()
        .resource_mut::<crate::SaveLoadHost>()
        .finish(Err("save slot changed".into()));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
    assert_eq!(
        app.world().resource::<MenuState>().unavailable.as_deref(),
        Some("save slot changed")
    );
    app.world_mut()
        .resource_scope(|world, mut menu: Mut<MenuState>| {
            let books = world.resource::<Assets<MenuAsset>>();
            let handle = menu.asset.clone();
            menu.open(books.get(&handle).unwrap(), MenuPageId::Main);
            while menu.motion.as_ref().is_some_and(BookMotion::busy) {
                menu.motion.as_mut().unwrap().tick(|_| {});
            }
        });
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    assert!(matches!(
        app.world().resource::<NextState<AppState>>(),
        NextState::Unchanged
    ));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Escape);
    app.update();
    for _ in 0..20 {
        if matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Pending(AppState::InGame)
        ) {
            break;
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
    }
    assert!(matches!(
        app.world().resource::<NextState<AppState>>(),
        NextState::Pending(AppState::InGame)
    ));
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn book_restores_only_cameras_it_paused() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    let active = world.spawn((Camera3d::default(), Camera::default())).id();
    let inactive = world
        .spawn((
            Camera3d::default(),
            Camera {
                is_active: false,
                ..default()
            },
        ))
        .id();
    world.run_system_once(pause_cameras).unwrap();
    assert!(!world.get::<Camera>(active).unwrap().is_active);
    assert!(world.get::<BookPausedCamera>(active).is_some());
    assert!(world.get::<BookPausedCamera>(inactive).is_none());
    world.run_system_once(restore_cameras).unwrap();
    assert!(world.get::<Camera>(active).unwrap().is_active);
    assert!(!world.get::<Camera>(inactive).unwrap().is_active);
    assert!(world.get::<BookPausedCamera>(active).is_none());
}

#[test]
fn gameplay_book_entry_stops_every_sound_but_the_startup_book_does_not() {
    use bevy::ecs::system::RunSystemOnce;
    use cyrus_audio::sound::SoundRequest;
    let stops = |world: &mut World| {
        world
            .resource_mut::<Messages<SoundRequest>>()
            .drain()
            .filter(|request| matches!(request, SoundRequest::StopAll))
            .count()
    };
    let mut world = World::new();
    world.init_resource::<Messages<SoundRequest>>();
    world.run_system_once(pause_cameras).unwrap();
    assert_eq!(stops(&mut world), 0);
    world.insert_resource(cyrus_game::PauseBookEntry { page: 0 });
    world.run_system_once(pause_cameras).unwrap();
    assert_eq!(stops(&mut world), 1);
}

#[test]
fn navigation_wraps_and_skips_data_defined_disabled_entries() {
    let mut menu = MenuState {
        entries: vec![
            MenuItem {
                text: "First".into(),
                action: MenuAction::from(72),
                selectable: true,
                grayed: false,
                implemented: false,
                visible: true,
            },
            MenuItem {
                text: "Disabled".into(),
                action: MenuAction::from(80),
                selectable: true,
                grayed: true,
                implemented: false,
                visible: true,
            },
            MenuItem {
                text: "Last".into(),
                action: MenuAction::from(-2),
                selectable: true,
                grayed: false,
                implemented: true,
                visible: true,
            },
        ],
        selected: Some(0),
        ..default()
    };
    menu.navigate(1);
    assert_eq!(menu.selected, Some(2));
    menu.navigate(1);
    assert_eq!(menu.selected, Some(0));
    menu.navigate(-1);
    assert_eq!(menu.selected, Some(2));
    menu.entries[2].selectable = false;
    menu.navigate(1);
    assert_eq!(menu.selected, Some(0));
}
#[test]
fn load_rows_keep_slot_identity_and_limit_authored_labels() {
    let row = || MenuItem {
        text: "placeholder".into(),
        action: MenuAction::from(202),
        selectable: true,
        grayed: false,
        implemented: true,
        visible: true,
    };
    let mut menu = MenuState {
        entries: vec![row(), row(), row()],
        slots: vec![super::super::SaveSlot {
            source: super::super::SaveSlotSource::Native,
            slot: 19,
            revision: "rev-19".into(),
            modified_ms: 0,
            thumbnail: None,
            description: "123456789012345678901234567890123456789012345".into(),
        }],
        ..default()
    };
    menu.fill_load_rows();
    assert_eq!(
        menu.entries[0].text,
        "1234567890123456789012345678901234567890"
    );
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 19);
    assert_eq!(menu.slots[menu.slot_rows[&0]].revision, "rev-19");
    assert!(menu.entries[1].text.is_empty());
    assert!(!menu.entries[1].eligible());
    assert_eq!(menu.selected, Some(0));
}

#[test]
fn unsupported_slot_description_keeps_its_identity_and_metadata() {
    let description = "\u{fffd}CHAPTER";
    let slots = [super::super::SaveSlot {
        source: super::super::SaveSlotSource::Original { world_id: 5 },
        slot: 20,
        description: description.into(),
        revision: String::new(),
        modified_ms: 0,
        thumbnail: None,
    }];
    let mut item = MenuItem {
        text: String::new(),
        action: MenuAction::LoadSlot,
        selectable: true,
        grayed: false,
        implemented: true,
        visible: true,
    };
    assert_eq!(
        populate_slot_row(&slots, MenuPageId::Load, 0, 0, &mut item),
        Some(0)
    );
    assert_eq!(item.text, "<SAVE 20: UNSUPPORTED DESCRIPTION>");
    assert!(item.eligible());
    assert_eq!(slots[0].description, description);
    assert_eq!(slots[0].slot, 20);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn unsupported_description_on_inactive_load_page_does_not_break_book_painting() {
    let Ok(install) = cyrus_assets::install::GameInstall::locate(None) else {
        eprintln!("skipped: no install (unsupported save description book recovery)");
        return;
    };
    let cache = tempfile::tempdir().unwrap();
    cyrus_assets::startup::export_menu(&install, cache.path()).unwrap();
    let book: MenuAsset =
        serde_json::from_slice(&std::fs::read(cache.path().join("menu/book.menu")).unwrap())
            .unwrap();
    let mut menu = MenuState {
        preferences: Some(book.defaults.clone()),
        slots: vec![super::super::SaveSlot {
            source: super::super::SaveSlotSource::Original { world_id: 5 },
            slot: 20,
            description: "\u{fffd}CHAPTER".into(),
            revision: String::new(),
            modified_ms: 0,
            thumbnail: None,
        }],
        ..default()
    };
    assert!(matches!(
        super::super::menu_raster::paint(&book, &menu).unwrap(),
        super::super::menu_raster::Painted::Surfaces(_)
    ));
    menu.open(&book, MenuPageId::Load);
    assert!(matches!(
        super::super::menu_raster::paint(&book, &menu).unwrap(),
        super::super::menu_raster::Painted::Surfaces(_)
    ));
    assert_eq!(menu.slots[0].description, "\u{fffd}CHAPTER");
}

#[test]
fn save_and_load_pages_advance_by_their_authored_row_counts() {
    let row = |action| MenuItem {
        text: "row".into(),
        action,
        selectable: true,
        grayed: false,
        implemented: true,
        visible: true,
    };
    let mut menu = MenuState {
        page: MenuPageId::Load,
        entries: (0..9).map(|_| row(MenuAction::LoadSlot)).collect(),
        slots: (0..20)
            .map(|slot| super::super::SaveSlot {
                source: super::super::SaveSlotSource::Native,
                slot,
                description: format!("S{slot}"),
                revision: format!("r{slot}"),
                modified_ms: 0,
                thumbnail: None,
            })
            .collect(),
        ..default()
    };
    menu.fill_load_rows();
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 0);
    menu.change_list_page(1);
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 10);
    menu.page = MenuPageId::Save;
    menu.list_pages.insert(MenuPageId::Save, 0);
    menu.entries = std::iter::once(row(MenuAction::NewSave))
        .chain((0..8).map(|_| row(MenuAction::SaveSlot)))
        .collect();
    menu.fill_load_rows();
    assert_eq!(menu.slots[menu.slot_rows[&1]].slot, 2);
    assert_eq!(menu.entries[0].action, MenuAction::NewSave);
    assert_eq!(menu.slot_rows.len(), 8);
    menu.change_list_page(1);
    assert_eq!(menu.entries[0].action, MenuAction::SaveSlot);
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 10);
    assert_eq!(menu.slots[menu.slot_rows[&1]].slot, 11);
    assert_eq!(menu.slots[menu.slot_rows[&8]].slot, 18);
    assert_eq!(menu.slot_rows.len(), 9);
    menu.change_list_page(100);
    assert_eq!(menu.list_page(MenuPageId::Save), 2);
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 19);
    assert_eq!(menu.slot_rows.len(), 1);
    menu.change_list_page(-100);
    assert_eq!(menu.list_page(MenuPageId::Save), 0);
    assert_eq!(menu.entries[0].action, MenuAction::NewSave);
    assert_eq!(menu.entries[0].text, "<NEW SAVE GAME>");
    menu.slots = vec![super::super::SaveSlot {
        source: super::super::SaveSlotSource::Original { world_id: 15 },
        slot: 2,
        description: "ORIGINAL".into(),
        revision: String::new(),
        modified_ms: 0,
        thumbnail: None,
    }];
    menu.list_pages.insert(MenuPageId::Save, 0);
    menu.fill_load_rows();
    assert!(
        menu.slot_rows.is_empty(),
        "original slots must never be overwrite targets"
    );
    menu.page = MenuPageId::Load;
    menu.entries = (0..9).map(|_| row(MenuAction::LoadSlot)).collect();
    menu.fill_load_rows();
    assert_eq!(menu.slots[menu.slot_rows[&0]].description, "ORIGINAL");
}

#[test]
fn load_page_boundaries_do_not_skip_rows_or_clear_the_last_selection() {
    let mut menu = MenuState {
        page: MenuPageId::Load,
        entries: (0..9)
            .map(|_| MenuItem {
                text: String::new(),
                action: MenuAction::LoadSlot,
                selectable: true,
                grayed: false,
                implemented: true,
                visible: true,
            })
            .collect(),
        slots: (2..12)
            .map(|slot| super::super::SaveSlot {
                source: super::super::SaveSlotSource::Native,
                slot,
                description: format!("S{slot}"),
                revision: format!("r{slot}"),
                modified_ms: 0,
                thumbnail: None,
            })
            .collect(),
        ..default()
    };
    menu.fill_load_rows();
    assert_eq!(menu.slot_rows.len(), 9);
    menu.change_list_page(1);
    assert_eq!(menu.list_page(MenuPageId::Load), 1);
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 11);
    assert_eq!(menu.slot_rows.len(), 1);
    let selected = menu.selected;
    menu.change_list_page(1);
    assert_eq!(menu.list_page(MenuPageId::Load), 1);
    assert_eq!(menu.selected, selected);
    menu.change_list_page(-1);
    assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 2);
    menu.change_list_page(-1);
    assert_eq!(menu.list_page(MenuPageId::Load), 0);
}

#[test]
fn painted_slot_rows_use_the_same_read_only_boundary_as_selection() {
    let slots = [
        super::super::SaveSlot {
            source: super::super::SaveSlotSource::Original { world_id: 8 },
            slot: 2,
            description: "ORIGINAL".into(),
            revision: String::new(),
            modified_ms: 0,
            thumbnail: None,
        },
        super::super::SaveSlot {
            source: super::super::SaveSlotSource::Native,
            slot: 2,
            description: "NATIVE".into(),
            revision: "native-revision".into(),
            modified_ms: 0,
            thumbnail: None,
        },
    ];
    let mut item = MenuItem {
        text: "authored placeholder".into(),
        action: MenuAction::SaveSlot,
        selectable: true,
        grayed: false,
        implemented: true,
        visible: true,
    };
    assert_eq!(
        populate_slot_row(&slots, MenuPageId::Save, 0, 1, &mut item),
        Some(1)
    );
    assert_eq!(item.text, "NATIVE");
    assert_eq!(
        populate_slot_row(&slots, MenuPageId::Load, 0, 0, &mut item),
        Some(0)
    );
    assert_eq!(item.text, "ORIGINAL");
    assert_eq!(item.action, MenuAction::LoadSlot);
    assert_eq!(
        populate_slot_row(&slots, MenuPageId::Save, 0, 0, &mut item),
        None
    );
    assert_eq!(item.action, MenuAction::NewSave);
    assert!(!item.grayed);
}

#[test]
fn movies_page_entries_unlock_with_their_movie_and_entry_one_is_never_gated() {
    let mut unlocks = cyrus_game::MovieUnlocks::default();
    assert!(!movie_entry_unlocked(MenuPageId::Movies, 305, unlocks));
    unlocks.unlock(4);
    assert!(movie_entry_unlocked(MenuPageId::Movies, 305, unlocks));
    assert!(!movie_entry_unlocked(MenuPageId::Movies, 304, unlocks));
    assert!(!movie_entry_unlocked(MenuPageId::Load, 305, unlocks));
    assert!(!movie_entry_unlocked(MenuPageId::Movies, 301, unlocks));
}
