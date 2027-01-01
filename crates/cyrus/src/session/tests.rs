//! Tests for `session`.
use super::*;
use bevy::prelude::Name;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn catalog_order_merges_storage_sources_by_time_and_keeps_metadata() {
    let older_native = json!({"slot": 2, "description": "native", "mods": ["test-mod"]});
    let newer_original = json!({"slot": 8, "source": {"type": "original", "world_id": 8}});
    let tied_native = json!({"slot": 3, "description": "newer-native"});
    assert_eq!(
        ordered_slot_values(vec![
            (1000, 2, older_native.clone()),
            (3000, 8, newer_original.clone()),
            (3000, 3, tied_native.clone()),
        ]),
        vec![tied_native, newer_original, older_native]
    );
}

#[test]
fn catalog_prefers_native_descriptions_without_removing_original_only_saves() {
    let native = json!({"slot": 2, "description": "Harbour", "revision": "native-r1"});
    let duplicate = json!({"slot": 12, "description": "Harbour", "source": {"type": "original", "world_id": 6}});
    let distinct =
        json!({"slot": 2, "description": "Palace", "source": {"type": "original", "world_id": 30}});
    let case_distinct = json!({"slot": 13, "description": "HARBOUR", "source": {"type": "original", "world_id": 6}});
    assert_eq!(
        ordered_slot_values(vec![
            (1000, 2, native.clone()),
            (4000, 12, duplicate.clone()),
            (3000, 2, distinct.clone()),
            (2000, 13, case_distinct.clone()),
        ]),
        vec![distinct.clone(), case_distinct, native]
    );
    assert_eq!(
        ordered_slot_values(vec![
            (4000, 12, duplicate.clone()),
            (3000, 2, distinct.clone())
        ]),
        vec![duplicate, distinct]
    );
}

#[test]
fn catalog_keeps_separate_native_saves_with_the_same_description() {
    let first = json!({"slot": 2, "description": "Harbour", "revision": "r1"});
    let second = json!({"slot": 3, "description": "Harbour", "revision": "r2"});
    assert_eq!(
        ordered_slot_values(vec![(1000, 2, first.clone()), (2000, 3, second.clone())]),
        vec![second, first]
    );
}

#[test]
fn sample_resolution_without_playback_does_not_read_audio_files() -> Result<()> {
    let cache = tempfile::tempdir()?;
    assert!(
        resolve_sample_sources(
            cache.path(),
            vec!["sounds/not-requested.wav".into()],
            &Default::default(),
        )?
        .is_empty()
    );
    Ok(())
}

#[test]
fn sample_resolution_matches_bytes_and_preserves_duplicate_path_order() -> Result<()> {
    let cache = tempfile::tempdir()?;
    std::fs::write(cache.path().join("first.wav"), b"same sample")?;
    std::fs::write(cache.path().join("second.wav"), b"same sample")?;
    std::fs::write(cache.path().join("other.wav"), b"another sample")?;
    let identity = blake3::hash(b"same sample").to_hex().to_string();
    assert_eq!(
        resolve_sample_sources(
            cache.path(),
            vec!["first.wav".into(), "other.wav".into(), "second.wav".into()],
            &std::collections::BTreeSet::from([identity.clone()]),
        )?,
        BTreeMap::from([(identity, "second.wav".into())])
    );
    Ok(())
}

#[test]
fn sample_resolution_rejects_missing_sources_and_reports_read_paths() -> Result<()> {
    let cache = tempfile::tempdir()?;
    let wanted = std::collections::BTreeSet::from(["absent source".into()]);
    let error = resolve_sample_sources(cache.path(), Vec::new(), &wanted).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("session sample source not found")
    );
    let error =
        resolve_sample_sources(cache.path(), vec!["missing.wav".into()], &wanted).unwrap_err();
    assert!(error.to_string().contains("session audio missing.wav"));
    Ok(())
}

#[test]
fn prepared_world_names_keep_current_alias_and_complete_world_census() {
    assert_eq!(
        session_world_names(8, "drint", [27, 8, 1].into_iter()),
        BTreeMap::from([(1, "1".into()), (8, "DRINT".into()), (27, "27".into())])
    );
    assert_eq!(
        session_world_names(8, "8", [8].into_iter()),
        BTreeMap::from([(8, "8".into())])
    );
}

#[test]
fn original_menu_request_without_install_keeps_live_state() {
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    world.init_resource::<cyrus_startup::SaveLoadHost>();
    let live = world.spawn(Name::new("untouched native session")).id();
    world
        .resource_mut::<cyrus_startup::SaveLoadHost>()
        .start(cyrus_startup::SaveLoadRequest::ImportOriginal {
            slot: 2,
            world_id: 15,
        })
        .unwrap();
    poll(&mut world);
    let result = world
        .resource_mut::<cyrus_startup::SaveLoadHost>()
        .take_result()
        .unwrap();
    let error = result.unwrap_err();
    assert!(error.contains("slot 2") && error.contains("world 15"));
    assert!(error.contains("install unavailable"));
    assert!(world.get_entity(live).is_ok());
    assert!(world.resource::<SessionBoundary>().is_idle());
    assert!(!world.resource::<NativeSessionLoad>().busy());
}

#[test]
fn rejected_original_book_load_reopens_load_page_after_rollback() {
    use bevy::prelude::{NextState, State};
    use cyrus_game::AppState;
    for current in [AppState::InGame, AppState::Menu] {
        let mut world = World::new();
        world.insert_resource(NativeSessionLoad {
            original_notice: true,
            slot_load: true,
            book: true,
            path: "original slot 0 world 30".into(),
            rollback_error: Some(anyhow::anyhow!("unsupported saved owner")),
            result: Some(Ok(())),
            ..Default::default()
        });
        world.init_resource::<SessionBoundary>();
        world.init_resource::<cyrus_startup::SaveLoadHost>();
        world.insert_resource(State::new(current));
        world.insert_resource(NextState::Pending(AppState::InGame));
        poll(&mut world);
        if current == AppState::Menu {
            assert!(matches!(
                world.resource::<NextState<AppState>>(),
                NextState::Unchanged
            ));
            assert!(!world.contains_resource::<cyrus_game::PauseBookEntry>());
        } else {
            assert!(matches!(
                world.resource::<NextState<AppState>>(),
                NextState::Pending(AppState::Menu)
            ));
            assert_eq!(world.resource::<cyrus_game::PauseBookEntry>().page, 2);
        }
        let error = world
            .resource_mut::<cyrus_startup::SaveLoadHost>()
            .take_result()
            .unwrap()
            .unwrap_err();
        assert!(error.contains("original slot 0 world 30"));
        assert!(error.contains("unsupported saved owner"));
    }
}

#[test]
fn original_book_rejection_without_restored_world_preserves_startup_transition() {
    use bevy::prelude::{NextState, State};
    use cyrus_game::AppState;
    let mut world = World::new();
    world.insert_resource(NativeSessionLoad {
        original_notice: true,
        slot_load: true,
        book: true,
        rollback_menu: true,
        path: "original slot 0 world 30".into(),
        result: Some(Err(anyhow::anyhow!("unsupported saved owner"))),
        ..Default::default()
    });
    world.init_resource::<SessionBoundary>();
    world.init_resource::<cyrus_startup::SaveLoadHost>();
    world.insert_resource(State::new(AppState::Menu));
    world.insert_resource(NextState::Pending(AppState::Loading));
    poll(&mut world);
    assert!(matches!(
        world.resource::<NextState<AppState>>(),
        NextState::Pending(AppState::Loading)
    ));
    assert!(!world.contains_resource::<cyrus_game::PauseBookEntry>());
    assert!(world.resource::<NativeSessionLoad>().rollback_menu);
    assert!(
        world
            .resource_mut::<cyrus_startup::SaveLoadHost>()
            .take_result()
            .unwrap()
            .unwrap_err()
            .contains("unsupported saved owner")
    );
}

fn synthetic_original_entry(world_id: u32) -> rgpre::import::savegame::SaveSlot {
    use rgpre::import::savegame::{SaveGame, SaveMetadata};
    rgpre::import::savegame::SaveSlot {
        game: SaveGame {
            metadata: SaveMetadata {
                version: *b"1.31",
                unknown_04: 0,
                unknown_08: 0,
                description: "Synthetic entry".into(),
                world_id,
                bitmap_filename: String::new(),
            },
            sections: vec![rgpre::import::savegame::SaveSection {
                name: *b"SCR3",
                data: vec![0; 640 * 480 * 2],
            }],
        },
        maps: BTreeMap::new(),
        logbook: None,
    }
}

#[test]
fn original_loading_screen_decodes_saved_framebuffer_without_bitmap_path() {
    let mut saved = synthetic_original_entry(30);
    saved.game.metadata.bitmap_filename = "not-a-host-path.bmp".into();
    let (pixels, _) = saved.game.sections[0].data.as_chunks_mut::<2>();
    for (target, value) in pixels.iter_mut().zip([0xf800_u16, 0x07e0, 0x001f, 0x8410]) {
        target.copy_from_slice(&value.to_le_bytes());
    }
    let request = original_slots::loading_request(&saved.game).unwrap();
    assert_eq!(request.world(), 30);
    assert_eq!(
        (request.screen().width, request.screen().height),
        (640, 480)
    );
    assert_eq!(
        &request.screen().rgba[..16],
        &[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 132, 130, 132, 255
        ]
    );
    assert!(
        cyrus_startup::SavedWorldLoadRequest::new(
            30,
            cyrus_assets::menu::MenuPicture {
                width: 640,
                height: 480,
                rgba: vec![0; 3],
            }
        )
        .is_err()
    );
}

#[test]
fn original_entry_rejects_missing_or_malformed_screen_before_checkpoint() {
    for malformed in [false, true] {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        let live = world
            .spawn(Name::new("live scene survives invalid screen"))
            .id();
        let mut saved = synthetic_original_entry(30);
        if malformed {
            saved.game.sections[0].data.pop();
        } else {
            saved.game.sections.clear();
        }
        let error = begin_original_entry(&mut world, 0, saved)
            .unwrap_err()
            .to_string();
        assert!(error.contains("30") && error.contains("SCR3"), "{error}");
        assert!(world.get_entity(live).is_ok());
        assert!(world.resource::<SessionBoundary>().is_idle());
        assert!(!world.resource::<NativeSessionLoad>().busy());
        assert!(!world.contains_resource::<cyrus_startup::SavedWorldLoadRequest>());
        assert!(!world.contains_resource::<cyrus_startup::WorldLoadRequest>());
    }
}

#[test]
fn same_world_original_load_defers_capture_until_entry_is_ready() {
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    queue_original_capture(&mut world, 2, synthetic_original_entry(15));
    assert!(world.resource::<SessionBoundary>().is_idle());
    let state = world.resource::<NativeSessionLoad>();
    assert!(state.busy());
    assert!(state.original_entry.is_some());
    assert!(!state.original_capture);
    assert!(state.original.is_none());
    assert_eq!(state.path, "original slot 2 world 15");
}

#[test]
fn original_world_entry_returns_to_load_book_before_capturing() {
    use bevy::prelude::{NextState, State};
    use cyrus_game::AppState;
    let mut world = World::new();
    world.insert_resource(State::new(AppState::InGame));
    world.init_resource::<NextState<AppState>>();
    world.init_resource::<SessionBoundary>();
    assert!(!pause_original_entry(&mut world));
    assert_eq!(world.resource::<cyrus_game::PauseBookEntry>().page, 2);
    assert!(matches!(
        world.resource::<NextState<AppState>>(),
        NextState::Pending(AppState::Menu)
    ));
    assert!(world.resource::<SessionBoundary>().is_idle());
    world.insert_resource(State::new(AppState::Menu));
    world.insert_resource(NextState::<AppState>::Unchanged);
    // A startup menu alone is not a paused gameplay baseline.
    assert!(!pause_original_entry(&mut world));
}

#[test]
fn original_startup_entry_requests_the_saved_world_and_waits_for_its_baseline() {
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    begin_original_entry(&mut world, 2, synthetic_original_entry(15)).unwrap();
    assert!(world.contains_resource::<cyrus_startup::SavedSessionLoading>());
    assert!(
        !world.contains_resource::<cyrus_startup::WorldLoadRequest>(),
        "save restoration must not request randomized destination artwork"
    );
    assert_eq!(
        world
            .resource::<cyrus_startup::SavedWorldLoadRequest>()
            .world(),
        15
    );
    let mut state = world.remove_resource::<NativeSessionLoad>().unwrap();
    poll_original_entry(&mut state, &mut world).unwrap();
    assert!(state.busy());
    assert_eq!(
        state
            .original_entry
            .as_ref()
            .unwrap()
            .saved
            .game
            .metadata
            .world_id,
        15
    );
    assert!(!state.original_capture);
    assert!(world.resource::<SessionBoundary>().is_idle());
}

#[test]
fn original_cross_world_entry_does_not_capture_the_previous_world() {
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    world.insert_resource(cyrus_world::lifecycle::CurrentScene {
        name: "ISLAND".into(),
        world: Some(1),
    });
    let previous = world.spawn(Name::new("previous world")).id();
    begin_original_entry(&mut world, 2, synthetic_original_entry(0)).unwrap();
    assert_eq!(
        world
            .resource::<cyrus_startup::SavedWorldLoadRequest>()
            .world(),
        0
    );
    let mut state = world.remove_resource::<NativeSessionLoad>().unwrap();
    poll_original_entry(&mut state, &mut world).unwrap();
    assert!(state.original_entry.is_some());
    assert!(!state.original_capture);
    assert!(world.resource::<SessionBoundary>().is_idle());
    assert!(world.get_entity(previous).is_ok());
    assert_eq!(
        world
            .resource::<cyrus_world::lifecycle::CurrentScene>()
            .world,
        Some(1)
    );
}

#[test]
fn original_world_entry_reports_preparation_failure_before_capture() {
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    begin_original_entry(&mut world, 2, synthetic_original_entry(15)).unwrap();
    world.insert_resource(cyrus_world::lifecycle::SceneLoadError(
        "synthetic failure".into(),
    ));
    let mut state = world.remove_resource::<NativeSessionLoad>().unwrap();
    let error = poll_original_entry(&mut state, &mut world)
        .unwrap_err()
        .to_string();
    assert!(error.contains("original slot 2 world 15") && error.contains("synthetic failure"));
    assert!(world.resource::<SessionBoundary>().is_idle());
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

#[test]
fn diagnostics_cannot_consume_book_slot_completion() {
    let mut world = World::new();
    world.insert_resource(NativeSessionLoad {
        book: true,
        slot_result: Some(Ok(json!({"slots":[]}))),
        ..Default::default()
    });
    world.init_resource::<cyrus_startup::SaveLoadHost>();
    for acknowledge in [false, true] {
        let error = slots_result(&mut world, acknowledge).unwrap_err();
        assert_eq!(error.to_string(), "book owns the native slot result");
        assert!(world.resource::<NativeSessionLoad>().slot_result.is_some());
    }
    poll(&mut world);
    assert!(!world.resource::<NativeSessionLoad>().book);
    assert!(world.resource::<NativeSessionLoad>().slot_result.is_none());
    assert_eq!(
        slots_result(&mut world, false).unwrap(),
        json!({"pending":true})
    );
}

#[test]
fn mod_save_completion_is_owned_and_failure_restores_previous_reload_target() {
    use cyrus_script::script::{DeathDispatch, LastSaveSelection};
    for failed in [false, true] {
        let mut world = World::new();
        world.insert_resource(DeathDispatch {
            last_save: Some(LastSaveSelection {
                slot: 1,
                description: "Redguard AutoSave".into(),
            }),
            ..Default::default()
        });
        world.insert_resource(NativeSessionLoad {
            mod_save: Some(ModSave {
                previous: Some(LastSaveSelection {
                    slot: 7,
                    description: "Manual save".into(),
                }),
            }),
            slot_result: Some(if failed {
                Err(anyhow::anyhow!("publication failed"))
            } else {
                Ok(json!({"slot":1}))
            }),
            ..Default::default()
        });
        assert_eq!(
            slots_result(&mut world, true).unwrap_err().to_string(),
            "mod owns the native slot result"
        );
        poll(&mut world);
        assert!(world.resource::<NativeSessionLoad>().mod_save.is_none());
        assert!(world.resource::<NativeSessionLoad>().slot_result.is_none());
        let selection = world
            .resource::<DeathDispatch>()
            .last_save
            .as_ref()
            .unwrap();
        assert_eq!(selection.slot, if failed { 7 } else { 1 });
    }
}

#[test]
fn slots_reject_competing_owners_and_retain_admitted_selection() -> Result<()> {
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    let root = std::env::temp_dir().join(format!(
        "cyrus-slot-admission-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    world.insert_resource(slots::SlotStore { root });
    world.init_resource::<cyrus_script::script::DeathDispatch>();
    world.resource_mut::<SessionBoundary>().capture_live()?;
    assert!(request_slots(&mut world, SlotOperation::List).is_err());
    assert!(
        world
            .resource::<cyrus_script::script::DeathDispatch>()
            .last_save
            .is_none()
    );
    // A fresh boundary models completion of the unrelated owner's operation.
    world.insert_resource(SessionBoundary::default());
    request_slots(
        &mut world,
        SlotOperation::Create {
            description: "Retained description".into(),
        },
    )?;
    let retained = world
        .resource::<cyrus_script::script::DeathDispatch>()
        .last_save
        .as_ref()
        .unwrap();
    assert_eq!(retained.description, "Retained description");
    assert!((2..=299).contains(&retained.slot));
    assert!(request_slots(&mut world, SlotOperation::List).is_err());
    assert!(slots_result(&mut world, true).is_err());
    Ok(())
}

#[test]
fn malformed_document_finishes_with_path_context_without_replacing_live_state() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "cyrus-session-load-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root)?;
    let path = root.join("malformed.cyrus");
    std::fs::write(&path, b"not a session document")?;
    let install = GameInstall {
        root: root.join("absent-install"),
    };
    let mut world = World::new();
    world.init_resource::<NativeSessionLoad>();
    world.init_resource::<SessionBoundary>();
    let live = world.spawn(Name::new("retained live session")).id();
    world
        .resource_mut::<NativeSessionLoad>()
        .start(path.display().to_string(), install.clone())?;
    assert!(
        world
            .resource_mut::<NativeSessionLoad>()
            .start(path.display().to_string(), install.clone())
            .is_err()
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while world.resource::<NativeSessionLoad>().busy() {
        ensure!(
            std::time::Instant::now() < deadline,
            "native load worker did not finish"
        );
        poll(&mut world);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        world
            .resource_mut::<NativeSessionLoad>()
            .start(path.display().to_string(), install)
            .is_err()
    );
    let first = world.resource::<NativeSessionLoad>().completion().unwrap();
    assert_eq!(
        world.resource::<NativeSessionLoad>().completion(),
        Some(first.clone())
    );
    let error = first.unwrap_err();
    world.resource_mut::<NativeSessionLoad>().acknowledge()?;
    assert!(world.resource::<NativeSessionLoad>().completion().is_none());
    assert!(error.contains(path.to_str().unwrap()), "{error}");
    assert!(error.contains("format/version unsupported"), "{error}");
    assert_eq!(
        world.get::<Name>(live).unwrap().as_str(),
        "retained live session"
    );
    assert!(
        world
            .resource_mut::<SessionBoundary>()
            .take_result()
            .is_none()
    );
    assert_eq!(std::fs::read(&path)?, b"not a session document");
    std::fs::remove_file(path)?;
    std::fs::remove_dir(root)?;
    Ok(())
}
