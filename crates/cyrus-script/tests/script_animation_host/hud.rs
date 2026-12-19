//! Hud contracts.
use super::*;

#[test]
fn manual_journal_append_persists_style_and_controls_without_changing_tags() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: Some("[\"7,Earlier\"]".into()),
        fail_save: false,
        writes: std::sync::Arc::clone(&writes),
    });
    let hud = ScriptHud::default();
    hud.configure(&hud_asset(), &preferences);
    hud.append_manual_entry("AB\rCD\x0bEF").unwrap();
    assert_eq!(hud.entries().unwrap(), ["7,Earlier", "9,AB\rCD\x0bEF"]);
    let snapshot = serde_json::to_value(hud.snapshot_journal().unwrap()).unwrap();
    assert_eq!(snapshot["seen"], serde_json::json!([]));
    assert_eq!(snapshot["notification"], true);
    let stored: Vec<String> = serde_json::from_str(&writes.lock().unwrap()[0]).unwrap();
    assert_eq!(stored, hud.entries().unwrap());
    let reloaded = ScriptHud::default();
    reloaded.configure(
        &hud_asset(),
        &Preferences::new(LogStore {
            load: Some(writes.lock().unwrap()[0].clone()),
            fail_save: false,
            writes: std::sync::Arc::default(),
        }),
    );
    assert_eq!(reloaded.entries().unwrap(), stored);
    for text in ["", "\n", "Ω", &"X".repeat(65)] {
        assert!(hud.append_manual_entry(text).is_err());
    }
    assert_eq!(writes.lock().unwrap().len(), 1);
}

#[test]
fn manual_journal_failed_write_preserves_entries_and_notification() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let writes = std::sync::Arc::default();
    let hud = ScriptHud::default();
    hud.configure(
        &hud_asset(),
        &Preferences::new(LogStore {
            load: Some("[\"7,Earlier\"]".into()),
            fail_save: true,
            writes: std::sync::Arc::clone(&writes),
        }),
    );
    let before = serde_json::to_value(hud.snapshot_journal().unwrap()).unwrap();
    assert!(
        hud.append_manual_entry("NEW")
            .unwrap_err()
            .to_string()
            .contains("manual logbook entry write")
    );
    assert_eq!(
        serde_json::to_value(hud.snapshot_journal().unwrap()).unwrap(),
        before
    );
    assert!(writes.lock().unwrap().is_empty());
}

#[test]
fn hud_snapshot_replacement_preserves_continuation_without_io_or_startup() {
    use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
    use cyrus_script::script::{CompassUse, ScriptHud, ScriptHudSnapshot};
    struct NoIo;
    impl PreferenceStore for NoIo {
        fn load(&self, key: PreferenceKey) -> anyhow::Result<Option<String>> {
            assert!(matches!(key, PreferenceKey::Menu), "unexpected HUD load");
            anyhow::bail!("unexpected load")
        }
        fn save(&self, _: PreferenceKey, _: &str) -> anyhow::Result<()> {
            panic!("unexpected save")
        }
    }
    let mut asset = inventory_fixture(&[(1, 0), (2, 1)]);
    asset.start_items = vec![1];
    asset.inventory.get_mut(&1).unwrap().add_items = vec![2];
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: None,
        fail_save: false,
        writes,
    });
    let hud = ScriptHud::default();
    hud.configure(&asset, &preferences);
    hud.select_item(1).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 0]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 1]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[0, 2]).unwrap();
    hud_call(Some(&hud), Native::AddLog, &[i32::from_le_bytes(*b"TEST")]).unwrap();
    assert!(hud.compass_input(true, CompassUse::Accepted));
    hud.request_health_feedback();
    hud.advance_health_feedback(false, 0, 0, 12);
    let mut saved = serde_json::to_value(hud.snapshot().unwrap()).unwrap();
    saved["inventory"]["items"]["1"]["count"] = 77.into();
    saved["inventory"]["items"]["1"]["hidden"] = true.into();
    // Menu preference loading happens before the replacement API is invoked.
    let no_io = Preferences::new(NoIo);
    let replacement = ScriptHud::from_snapshot(
        &asset,
        &no_io,
        serde_json::from_value::<ScriptHudSnapshot>(saved.clone()).unwrap(),
    )
    .unwrap();
    assert!(replacement.ready());
    assert_eq!(replacement.health_feedback_ticks(), 13);
    assert_eq!(
        serde_json::to_value(replacement.snapshot().unwrap()).unwrap(),
        saved
    );
    assert_eq!(
        replacement.inventory(None).unwrap().counts,
        [(1, 77), (2, 2)].into()
    );
    assert!(replacement.compass_input(true, CompassUse::Accepted));
    replacement.compass_input(false, CompassUse::Blocked);
    assert!(!replacement.compass_input(true, CompassUse::Accepted));
    assert_eq!(
        replacement.presentation(),
        ([Some((0, 2)), Some((1, 1))], true)
    );
    assert!(!replacement.presentation().1);
    hud_call(Some(&replacement), Native::ShowBitmap, &[1, 0]).unwrap();
    assert_eq!(replacement.presentation().0, [Some((0, 2)), Some((1, 0))]);
    assert!(
        hud.presentation().1,
        "replacement must not consume live notification"
    );
    assert_eq!(hud.inventory(None).unwrap().counts[&1], 1);
    replacement.reset_health_feedback();
    assert_eq!(replacement.health_feedback_ticks(), 25);
    assert_eq!(hud.health_feedback_ticks(), 13);
}

#[test]
fn hud_snapshot_rejects_invalid_candidates_without_mutating_live_state() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let asset = inventory_fixture(&[(1, 1)]);
    let preferences = Preferences::new(LogStore {
        load: None,
        fail_save: false,
        writes: Default::default(),
    });
    let hud = ScriptHud::default();
    hud.configure(&asset, &preferences);
    let saved = serde_json::to_value(hud.snapshot().unwrap()).unwrap();
    for (pointer, value) in [
        ("/version", serde_json::json!(1)),
        ("/health_feedback_ticks", serde_json::json!(51)),
        ("/frames", serde_json::json!(4)),
        ("/next_slot", serde_json::json!(2)),
        ("/powerups", serde_json::json!([[2, 0], null])),
        ("/powerups", serde_json::json!([[0, 3], null])),
        ("/powerups", serde_json::json!([[0, 1], [1, 1]])),
        ("/inventory/version", serde_json::json!(2)),
        ("/journal/version", serde_json::json!(2)),
    ] {
        let mut invalid = saved.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        assert!(
            ScriptHud::from_snapshot(
                &asset,
                &preferences,
                serde_json::from_value(invalid).unwrap(),
            )
            .is_err(),
            "accepted {pointer}"
        );
        assert_eq!(
            serde_json::to_value(hud.snapshot().unwrap()).unwrap(),
            saved
        );
    }
    let mut changed = inventory_fixture(&[(1, 1)]);
    changed.labels.insert("TEST".into(), "Changed".into());
    assert!(ScriptHud::from_snapshot(&changed, &preferences, hud.snapshot().unwrap(),).is_err());
}

#[test]
fn hud_snapshot_rejects_unconfigured_and_failed_local_state() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let hud = ScriptHud::default();
    assert!(hud.snapshot().is_err());
    let asset = hud_asset();
    let broken = Preferences::new(LogStore {
        load: Some("malformed journal".into()),
        fail_save: false,
        writes: Default::default(),
    });
    hud.configure(&asset, &broken);
    assert!(
        hud.ready(),
        "HUD readiness does not erase journal load errors"
    );
    assert!(hud.snapshot().unwrap_err().to_string().contains("journal"));
    assert!(hud.entries().is_err());
    let mut invalid = inventory_fixture(&[(1, 0)]);
    invalid.start_items = vec![2];
    let hud = ScriptHud::default();
    hud.configure(&invalid, &broken);
    assert!(!hud.ready());
    assert!(hud.snapshot().is_err());
}

#[test]
fn script_menu_items_take_installed_text_and_report_the_committed_value() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let hud = ScriptHud::default();
    hud.configure(&hud_asset(), &Preferences::default());
    let tag = i32::from_le_bytes(*b"TEST");
    let none = i32::from_le_bytes(*b"NONE");
    // Nothing is committed yet, so the first item's value is reported; a label without an
    // installed entry adds nothing.
    let value = |calls: &[(Native, &[i32])]| hud_calls(&hud, calls).unwrap();
    assert_eq!(
        value(&[
            (Native::MenuAddItem, &[none, 0, 9]),
            (Native::MenuSelection, &[])
        ]),
        0
    );
    assert_eq!(
        value(&[
            (Native::MenuNew, &[]),
            (Native::MenuAddItem, &[tag, 0, 7]),
            (Native::MenuSelection, &[]),
        ]),
        7
    );
}

#[test]
fn script_menu_proc_highlights_with_the_controls_and_commits_on_release() {
    use bevy::prelude::{App, AppExtStates, ButtonInput, KeyCode, MinimalPlugins};
    use cyrus_game::preferences::Preferences;
    use cyrus_script::{
        player::input::PlayerInput,
        script::{PlayerControllerInput, PlayerInputs, ScriptClock, ScriptHud, ScriptInputs},
    };
    use cyrus_script::{
        player::{
            PlayerPlugin,
            input::{Gait, LocomotionClaim, LocomotionClaimed, PlayerBindings},
        },
        script::ScriptActors,
    };
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<cyrus_game::AppState>()
        .init_resource::<cyrus_game::fidelity::Fidelity>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(PlayerBindings::from_codes([72, 80, 75, 77, 42, 57, 56, 29]).unwrap())
        .init_resource::<ScriptActors>()
        .add_plugins(PlayerPlugin);
    let hud = ScriptHud::default();
    let mut asset = hud_asset();
    asset.labels.insert("SECO".into(), "Second topic".into());
    hud.configure(&asset, &Preferences::default());
    let call = |index: u16, name: Native, kind: CallKind, arguments: &[i32]| Operation::Call {
        call: Call {
            function_id: index,
            kind,
            target: Object::Me,
            function: name,
            arguments: arguments
                .iter()
                .map(|value| Value::Integer { value: *value })
                .collect(),
        },
    };
    let test = i32::from_le_bytes(*b"TEST");
    let empty = i32::from_le_bytes(*b"SECO");
    let mut data = scripts(vec![
        call(3, Native::MenuNew, CallKind::Function, &[]),
        call(4, Native::MenuAddItem, CallKind::Function, &[test, 0, 7]),
        call(4, Native::MenuAddItem, CallKind::Function, &[empty, 1, 8]),
        call(5, Native::MenuProc, CallKind::Task, &[]),
        Operation::Assign {
            destination: Place::Local { index: 0 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: 6,
                        kind: CallKind::Function,
                        target: Object::Me,
                        function: Native::MenuSelection,
                        arguments: vec![],
                    }),
                },
                rest: vec![],
            },
        },
        Operation::Assign {
            destination: Place::Flag { index: 0 },
            formula: Formula {
                first: Value::Integer { value: 7 },
                rest: vec![],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.actors.get_mut("ACTOR").unwrap().program.variables = vec![0];
    data.actors.get_mut("ACTOR").unwrap().instance_variables = vec![vec![0]];
    for (name, param_count, kind) in [
        (Native::MenuNew, 0, CallKind::Function),
        (Native::MenuAddItem, 3, CallKind::Function),
        (Native::MenuProc, 0, CallKind::Task),
        (Native::MenuSelection, 0, CallKind::Function),
    ] {
        data.definition.functions.push(Function {
            name,
            param_count,
            kind,
        });
    }
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    let id = world.id(0).unwrap();
    let mut variable = 0;
    let rounds = [
        (false, false, false),
        (false, true, false),
        (false, false, false),
        (false, false, true),
        (false, false, false),
        (false, false, false),
    ];
    for (round, (up, down, select)) in rounds.into_iter().enumerate() {
        app.world_mut().resource_mut::<ScriptActors>().current = Some(world);
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        for (pressed, key) in [
            (up, KeyCode::ArrowUp),
            (down, KeyCode::ArrowDown),
            (select, KeyCode::ControlLeft),
        ] {
            if pressed {
                keys.press(key);
            }
        }
        app.insert_resource(LocomotionClaimed(Some(LocomotionClaim {
            heading: 0,
            travel: 0,
            speed: 0.0,
            gait: Gait::Walk,
            jump: false,
            tuning: Default::default(),
        })));
        app.update();
        world = app
            .world_mut()
            .resource_mut::<ScriptActors>()
            .current
            .take()
            .unwrap();
        let held = app.world().resource::<PlayerInput>();
        let inputs = ScriptInputs {
            hud: Some(&hud),
            clock: ScriptClock {
                nominal_ticks: Some(1),
                frame_scale: Some(256),
                combat_clock_sample: Some(100 + 10 * round as u32),
                ..Default::default()
            },
            player: PlayerInputs {
                player_controller: Some(PlayerControllerInput {
                    held,
                    walk_mode: false,
                    auto_defend: false,
                    steer: None,
                    claim: None,
                    probes: None,
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        for stage in [TASKS, BODY] {
            world.advance(id, stage, inputs, None, None, 30).unwrap();
        }
        assert!(
            world.actors()[0].failure().is_none(),
            "{:?}",
            world.actors()[0].failure()
        );
        variable = world.actors()[0].runtime().unwrap().variables()[0]
            .integer()
            .unwrap();
        if world.flags() == [7] {
            break;
        }
    }
    assert_eq!(
        world.flags(),
        [7],
        "the menu task completed and the script resumed"
    );
    // A used topic remains selectable. Physical Down selects the second item,
    // despite the mod claim; Control release commits its installed action.
    assert_eq!(variable, 8, "physical down selected the second topic");
    assert_eq!(world.globals().menu_state(), 0, "the menu closed");
}

#[test]
fn script_powerup_dispatch_validates_installed_frames_and_retains_slot_order() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let hud = ScriptHud::default();
    assert!(hud_call(None, Native::ShowBitmap, &[0, 0]).is_err());
    assert!(hud_call(Some(&hud), Native::ShowBitmap, &[0, 0]).is_err());
    hud.configure(&hud_asset(), &Preferences::default());
    hud_call(Some(&hud), Native::ShowBitmap, &[0, 0]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 0]).unwrap();
    assert_eq!(hud.presentation().0, [Some((0, 0)), None]);
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 1]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[0, 2]).unwrap();
    assert_eq!(hud.presentation().0, [Some((0, 2)), Some((1, 1))]);
    hud_call(Some(&hud), Native::UnShowBitmap, &[0]).unwrap();
    assert_eq!(hud.presentation().0, [None, Some((1, 1))]);
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 0]).unwrap();
    hud_call(Some(&hud), Native::UnShowBitmap, &[1]).unwrap();
    assert_eq!(
        hud.presentation().0,
        [None, Some((1, 1))],
        "clears only the first matching ID"
    );
    for values in [[-1, 0], [2, 0], [0, -1], [0, 3]] {
        assert!(hud_call(Some(&hud), Native::ShowBitmap, &values).is_err());
    }
    assert_eq!(hud.presentation().0, [None, Some((1, 1))]);
}

#[test]
fn script_logbook_dispatch_writes_installed_text_before_notifying_and_suppresses_tags() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: None,
        fail_save: false,
        writes: std::sync::Arc::clone(&writes),
    });
    let hud = ScriptHud::default();
    hud.configure(&hud_asset(), &preferences);
    let tag = i32::from_le_bytes(*b"TEST");
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    assert_eq!(hud.entries().unwrap(), ["A new journal entry."]);
    assert!(hud.presentation().1);
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    hud_call(Some(&hud), Native::AddLog, &[i32::from_le_bytes(*b"NONE")]).unwrap();
    assert!(!hud.presentation().1);
    hud_call(Some(&hud), Native::AddLog, &[i32::from_le_bytes(*b"EMPT")]).unwrap();
    assert!(
        hud.presentation().1,
        "an installed empty entry is still written"
    );
    assert_eq!(hud.entries().unwrap(), ["A new journal entry.", ""]);
    assert_eq!(writes.lock().unwrap().len(), 2);
    let reloaded = ScriptHud::default();
    reloaded.configure(
        &hud_asset(),
        &Preferences::new(LogStore {
            load: writes.lock().unwrap().last().cloned(),
            fail_save: false,
            writes: std::sync::Arc::clone(&writes),
        }),
    );
    assert_eq!(reloaded.entries().unwrap(), hud.entries().unwrap());
    assert!(
        !reloaded.presentation().1,
        "loading retained text is not a new notification"
    );
}

#[test]
fn failed_logbook_storage_does_not_notify_or_overwrite_and_tag_is_still_suppressed() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    for load in [Some("broken".into()), Some("[\"Earlier entry.\"]".into())] {
        let writes = std::sync::Arc::default();
        let preferences = Preferences::new(LogStore {
            load: load.clone(),
            fail_save: true,
            writes: std::sync::Arc::clone(&writes),
        });
        let hud = ScriptHud::default();
        hud.configure(&hud_asset(), &preferences);
        let tag = i32::from_le_bytes(*b"TEST");
        assert!(hud_call(Some(&hud), Native::AddLog, &[tag]).is_err());
        assert!(!hud.presentation().1);
        assert!(writes.lock().unwrap().is_empty());
        if load.as_deref() == Some("broken") {
            assert!(hud.entries().is_err());
        } else {
            assert_eq!(hud.entries().unwrap(), ["Earlier entry."]);
        }
        hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
        assert!(!hud.presentation().1);
    }
}

#[test]
fn full_logbook_tag_table_does_not_retain_new_tags() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let writes = std::sync::Arc::default();
    let hud = ScriptHud::default();
    hud.configure(
        &hud_asset(),
        &Preferences::new(LogStore {
            load: None,
            fail_save: false,
            writes: std::sync::Arc::clone(&writes),
        }),
    );
    for tag in 1..=400 {
        hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    }
    let tag = i32::from_le_bytes(*b"TEST");
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    assert_eq!(
        hud.entries().unwrap(),
        ["A new journal entry.", "A new journal entry."]
    );
}

#[test]
fn journal_replacement_preserves_text_tags_and_pending_notification_without_io() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{Journal, JournalSnapshot, ScriptHud};
    let asset = hud_asset();
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: Some("[\"Earlier Ω entry.\"]".into()),
        fail_save: false,
        writes: std::sync::Arc::clone(&writes),
    });
    let hud = ScriptHud::default();
    hud.configure(&asset, &preferences);
    let tag = i32::from_le_bytes(*b"TEST");
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    hud_call(Some(&hud), Native::AddLog, &[i32::from_le_bytes(*b"NONE")]).unwrap();
    let encoded = serde_json::to_string(&hud.snapshot_journal().unwrap()).unwrap();
    assert!(
        hud.presentation().1,
        "capture must not consume the pending notification"
    );
    let before = writes.lock().unwrap().clone();
    struct CountLoads(LogStore, std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl cyrus_game::preferences::PreferenceStore for CountLoads {
        fn load(
            &self,
            key: cyrus_game::preferences::PreferenceKey,
        ) -> anyhow::Result<Option<String>> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            cyrus_game::preferences::PreferenceStore::load(&self.0, key)
        }
        fn save(
            &self,
            key: cyrus_game::preferences::PreferenceKey,
            text: &str,
        ) -> anyhow::Result<()> {
            cyrus_game::preferences::PreferenceStore::save(&self.0, key, text)
        }
    }
    let loads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let candidate_preferences = Preferences::new(CountLoads(
        LogStore {
            load: Some("malformed backend must not be loaded".into()),
            fail_save: false,
            writes: std::sync::Arc::clone(&writes),
        },
        std::sync::Arc::clone(&loads),
    ));
    let loads_before = loads.load(std::sync::atomic::Ordering::Relaxed);
    let mut replacement = Journal::from_snapshot(
        &asset,
        &candidate_preferences,
        serde_json::from_str::<JournalSnapshot>(&encoded).unwrap(),
    )
    .unwrap();
    assert_eq!(
        loads.load(std::sync::atomic::Ordering::Relaxed),
        loads_before,
        "replacement must not read the backend"
    );
    assert_eq!(writes.lock().unwrap().as_slice(), before);
    assert_eq!(
        replacement.entries().unwrap(),
        ["Earlier Ω entry.", "A new journal entry."]
    );
    assert!(replacement.take_notification());
    assert!(!replacement.take_notification());
    replacement.add_log(tag).unwrap();
    replacement.add_log(i32::from_le_bytes(*b"NONE")).unwrap();
    assert_eq!(writes.lock().unwrap().as_slice(), before);
    let empty = i32::from_le_bytes(*b"EMPT");
    replacement.add_log(empty).unwrap();
    hud_call(Some(&hud), Native::AddLog, &[empty]).unwrap();
    assert_eq!(replacement.entries().unwrap(), hud.entries().unwrap());
    assert_eq!(
        serde_json::to_value(replacement.snapshot().unwrap()).unwrap(),
        serde_json::to_value(hud.snapshot_journal().unwrap()).unwrap()
    );
}

#[test]
fn journal_replacement_rejects_incompatible_or_invalid_state_without_touching_live_hud() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{Journal, JournalSnapshot, ScriptHud};
    let asset = hud_asset();
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: None,
        fail_save: false,
        writes: std::sync::Arc::clone(&writes),
    });
    let hud = ScriptHud::default();
    assert!(hud.snapshot_journal().is_err());
    hud.configure(&asset, &preferences);
    hud_call(Some(&hud), Native::AddLog, &[i32::from_le_bytes(*b"TEST")]).unwrap();
    let saved = serde_json::to_value(hud.snapshot_journal().unwrap()).unwrap();
    let before = writes.lock().unwrap().clone();
    for (field, value) in [
        ("version", serde_json::json!(2)),
        ("seen", serde_json::json!([0])),
        ("seen", serde_json::json!([1, 1])),
        ("seen", serde_json::json!((1..=401).collect::<Vec<i32>>())),
        ("labels", serde_json::json!({})),
    ] {
        let mut invalid = saved.clone();
        invalid[field] = value;
        let invalid: JournalSnapshot = serde_json::from_value(invalid).unwrap();
        assert!(
            Journal::from_snapshot(&asset, &preferences, invalid).is_err(),
            "{field}"
        );
        assert_eq!(
            serde_json::to_value(hud.snapshot_journal().unwrap()).unwrap(),
            saved
        );
        assert_eq!(writes.lock().unwrap().as_slice(), before);
    }
    let mut changed = hud_asset();
    changed
        .labels
        .insert("TEST".into(), "changed installed text".into());
    assert!(
        Journal::from_snapshot(
            &changed,
            &preferences,
            serde_json::from_value(saved).unwrap()
        )
        .is_err()
    );
    let broken = ScriptHud::default();
    broken.configure(
        &asset,
        &Preferences::new(LogStore {
            load: Some("malformed".into()),
            fail_save: false,
            writes: std::sync::Arc::clone(&writes),
        }),
    );
    assert!(broken.snapshot_journal().is_err());
    assert_eq!(writes.lock().unwrap().as_slice(), before);
}

#[test]
fn journal_replacement_retains_full_tag_table_and_failed_write_suppression() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{Journal, ScriptHud};
    let asset = hud_asset();
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: Some("[\"Accepted before failure.\"]".into()),
        fail_save: true,
        writes: std::sync::Arc::clone(&writes),
    });
    let hud = ScriptHud::default();
    hud.configure(&asset, &preferences);
    let tag = i32::from_le_bytes(*b"TEST");
    assert!(hud_call(Some(&hud), Native::AddLog, &[tag]).is_err());
    let working = Preferences::new(LogStore {
        load: None,
        fail_save: false,
        writes: std::sync::Arc::clone(&writes),
    });
    let mut replacement =
        Journal::from_snapshot(&asset, &working, hud.snapshot_journal().unwrap()).unwrap();
    replacement.add_log(tag).unwrap();
    assert_eq!(replacement.entries().unwrap(), ["Accepted before failure."]);
    assert!(!replacement.take_notification());
    assert!(writes.lock().unwrap().is_empty());
    for unknown in 1..400 {
        replacement.add_log(unknown).unwrap();
    }
    let empty = i32::from_le_bytes(*b"EMPT");
    let full = replacement.snapshot().unwrap();
    let mut full = Journal::from_snapshot(&asset, &working, full).unwrap();
    full.add_log(empty).unwrap();
    full.add_log(empty).unwrap();
    assert_eq!(
        full.entries().unwrap(),
        ["Accepted before failure.", "", ""]
    );
    assert_eq!(writes.lock().unwrap().len(), 2);
}

#[test]
fn print_single_parm_retains_the_script_name_and_value_up_to_the_console_limit() {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Function,
                target: Object::Me,
                function: Native::PrintSingleParm,
                arguments: vec![Value::Integer { value: -7 }],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::PrintSingleParm,
        param_count: 1,
        kind: CallKind::Function,
    });
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    let id = world.id(0).unwrap();
    for _ in 0..70 {
        world
            .step(id, cyrus_script::script::Thread::Main, 20)
            .unwrap();
    }
    let lines = world.globals().printed_lines();
    assert_eq!(lines.len(), 66);
    assert_eq!(lines[0], "ACTOR -7");
}
