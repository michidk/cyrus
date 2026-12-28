//! Tests for `activation`.
use super::GameplayGlobals;
use super::{NativeSource, ScriptActorId};
use crate::script::JumpMotion;
use cyrus_game::random::EngineRandom;
use cyrus_soup::AnimationGroup;

impl GameplayGlobals {
    /// Both preliminary halves, refusing the pending action the world owns.
    fn prepare_player_controller(
        &mut self,
        nominal_ticks: u32,
        queued_motion: JumpMotion,
        falling: JumpMotion,
        sliding: u8,
    ) -> anyhow::Result<bool> {
        self.begin_player_controller(nominal_ticks, queued_motion, falling)?;
        anyhow::ensure!(
            !self.player_pending_action() || sliding != 0,
            "player controller: pending action 74 execution unavailable"
        );
        self.finish_player_controller(nominal_ticks)
    }
}

fn controller_settings() -> cyrus_assets::script::DialogueSettings {
    cyrus_assets::script::DialogueSettings {
        menu_start: [0, 0],
        max_menu_items: 300,
        max_dialog_lines: 16,
        max_text_width: 320,
        menu_traverse_delay: 1,
        print_text: true,
        use_speech: false,
        max_distance: 1024,
        rtx_filename: "TEST.RTX".into(),
    }
}

fn controller_globals() -> GameplayGlobals {
    let mut globals = GameplayGlobals::new_session();
    globals.prepare_dialogue(&controller_settings()).unwrap();
    globals.selected_health = Some(
        serde_json::from_value(serde_json::json!({
            "maximum":100,"displayed":0,"hit_inhibited":false
        }))
        .unwrap(),
    );
    globals
}

#[test]
fn native_source_snapshot_rebinds_identity_and_legacy_remains_unknown() {
    let mut globals = GameplayGlobals::new_session();
    globals.native_source = NativeSource::Actor {
        generation: 7,
        index: 2,
    };
    let saved = globals.snapshot();
    let actors = [(
        ScriptActorId {
            generation: 7,
            index: 2,
        },
        ScriptActorId {
            generation: 11,
            index: 4,
        },
    )];
    let restored = GameplayGlobals::from_snapshot(
        saved.clone(),
        &controller_settings(),
        &actors,
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(
        restored.native_source,
        NativeSource::Actor {
            generation: 11,
            index: 4
        }
    ));
    let departed = GameplayGlobals::from_snapshot(
        saved.clone(),
        &controller_settings(),
        &[],
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(
        departed.native_source,
        NativeSource::Actor {
            generation: u64::MAX,
            index: 2
        }
    ));
    let mut legacy = serde_json::to_value(saved).unwrap();
    legacy.as_object_mut().unwrap().remove("native_source");
    let restored = GameplayGlobals::from_snapshot(
        serde_json::from_value(legacy).unwrap(),
        &controller_settings(),
        &[],
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(restored.native_source, NativeSource::Unknown));
}

#[test]
fn session_snapshot_retains_prevalidation_admission_and_results() {
    for used in [false, true] {
        for result in [
            None,
            Some(super::super::OrdinaryGroundPrevalidation {
                rollback: true,
                sliding: false,
            }),
            Some(super::super::OrdinaryGroundPrevalidation {
                rollback: false,
                sliding: true,
            }),
        ] {
            let mut globals = controller_globals();
            globals.ground_prevalidation_used = used;
            globals.ground_prevalidation = result;
            let saved = serde_json::to_vec(&globals.snapshot()).unwrap();
            let restored = GameplayGlobals::from_snapshot(
                serde_json::from_slice(&saved).unwrap(),
                &controller_settings(),
                &[],
                &(0..16).map(|channel| (channel, channel)).collect(),
            )
            .unwrap();
            assert_eq!(restored.ground_prevalidation_used, used);
            assert_eq!(restored.ground_prevalidation, result);
        }
    }
}

#[test]
fn replacement_retains_separate_action_inhibition_and_ledge_result() {
    for inhibition in [None, Some(0), Some(16), Some(255)] {
        for result in [None, Some(0), Some(-1), Some(i32::MAX)] {
            let mut globals = controller_globals();
            globals.selected_action_inhibition = inhibition;
            globals.selected_ledge_result = result;
            let saved = serde_json::to_vec(&globals.snapshot()).unwrap();
            let restored = GameplayGlobals::from_snapshot(
                serde_json::from_slice(&saved).unwrap(),
                &controller_settings(),
                &[],
                &(0..16).map(|channel| (channel, channel)).collect(),
            )
            .unwrap();
            assert_eq!(restored.selected_action_inhibition, inhibition);
            assert_eq!(restored.selected_ledge_result, result);
            globals.initialize_player_controller();
            assert_eq!(globals.selected_action_inhibition, Some(0));
            assert_eq!(globals.selected_ledge_result, result);
        }
    }
}

#[test]
fn death_override_group_survives_replacement_and_explicit_initialization_clears_it() {
    assert_eq!(
        GameplayGlobals::default().player_death_override_group(),
        None
    );
    for group in [0, 13, 74, 121, 255] {
        let mut globals = controller_globals();
        globals.initialize_player_controller();
        globals.controller_prelude.as_mut().unwrap().override_group = group;
        let saved = serde_json::to_vec(&globals.snapshot()).unwrap();
        let mut restored = GameplayGlobals::from_snapshot(
            serde_json::from_slice(&saved).unwrap(),
            &controller_settings(),
            &[],
            &(0..16).map(|channel| (channel, channel)).collect(),
        )
        .unwrap();
        assert_eq!(restored.player_death_override_group(), Some(group));
        restored.initialize_player_controller();
        assert_eq!(restored.player_death_override_group(), Some(0));
    }
}

#[test]
fn death_inhibition_and_animation_group_remain_independent_through_replacement() {
    assert_eq!(GameplayGlobals::default().player_hit_inhibited(), None);
    for group in [0, 13, 74, 121] {
        for inhibited in [false, true] {
            let mut globals = controller_globals();
            globals.initialize_player_controller();
            globals.controller_prelude.as_mut().unwrap().override_group = group;
            globals
                .selected_health
                .as_mut()
                .unwrap()
                .set_hit_inhibited(inhibited);
            let saved = serde_json::to_vec(&globals.snapshot()).unwrap();
            let mut restored = GameplayGlobals::from_snapshot(
                serde_json::from_slice(&saved).unwrap(),
                &controller_settings(),
                &[],
                &(0..16).map(|channel| (channel, channel)).collect(),
            )
            .unwrap();
            assert_eq!(restored.player_hit_inhibited(), Some(inhibited));
            assert_eq!(restored.player_death_override_group(), Some(group));
            assert_eq!(
                restored
                    .prepare_player_controller(0, JumpMotion::NONE, JumpMotion::NONE, 0)
                    .unwrap(),
                inhibited
            );
            restored.initialize_player_controller();
            assert_eq!(restored.player_hit_inhibited(), Some(false));
            assert_eq!(restored.player_death_override_group(), Some(0));
        }
    }
}

#[test]
fn boolean_only_death_override_snapshot_cannot_invent_a_group() {
    let mut globals = controller_globals();
    globals.initialize_player_controller();
    let mut saved = serde_json::to_value(globals.snapshot()).unwrap();
    let controller = saved["controller_prelude"].as_object_mut().unwrap();
    controller.remove("override_group");
    controller.insert("override_active".into(), serde_json::json!(true));
    assert!(serde_json::from_value::<super::GameplayGlobalsSnapshot>(saved).is_err());
}

#[test]
fn replacement_preserves_known_and_unknown_lineup_results() {
    for result in [None, Some(0), Some(-1), Some(17)] {
        let mut globals = controller_globals();
        globals.lineup_result = result;
        let saved = serde_json::to_vec(&globals.snapshot()).unwrap();
        let restored = GameplayGlobals::from_snapshot(
            serde_json::from_slice(&saved).unwrap(),
            &controller_settings(),
            &[],
            &(0..16).map(|channel| (channel, channel)).collect(),
        )
        .unwrap();
        assert_eq!(restored.lineup_result, result);
        assert_eq!(globals.lineup_result, result);
    }
}

#[test]
fn controller_prelude_requires_initializer_and_preserves_timer_order() {
    let mut globals = controller_globals();
    assert!(
        globals
            .prepare_player_controller(1, JumpMotion::NONE, JumpMotion::NONE, 0)
            .is_err()
    );
    globals.initialize_player_controller();
    globals
        .prepare_player_controller(u32::MAX, JumpMotion::NONE, JumpMotion::NONE, 0)
        .unwrap();
    let state = globals.controller_prelude.as_mut().unwrap();
    state.conditional_ticks = 10;
    state.action_ticks = 7;
    state.secondary_ticks = u32::MAX;
    globals.selected_action_inhibition = Some(16);
    globals
        .prepare_player_controller(4, JumpMotion::STANDING, JumpMotion::NONE, 0)
        .unwrap();
    assert_eq!(globals.selected_action_inhibition, Some(12));
    let state = globals.controller_prelude.as_ref().unwrap();
    assert_eq!(
        (
            state.conditional_ticks,
            state.action_ticks,
            state.secondary_ticks
        ),
        (10, 3, u32::MAX - 4)
    );
    globals
        .prepare_player_controller(4, JumpMotion::NONE, JumpMotion::STANDING, 0)
        .unwrap();
    assert_eq!(
        globals
            .controller_prelude
            .as_ref()
            .unwrap()
            .conditional_ticks,
        10
    );
    globals
        .prepare_player_controller(4, JumpMotion::NONE, JumpMotion::NONE, 0)
        .unwrap();
    assert_eq!(
        globals
            .controller_prelude
            .as_ref()
            .unwrap()
            .conditional_ticks,
        6
    );
    globals
        .prepare_player_controller(u32::MAX, JumpMotion::NONE, JumpMotion::NONE, 0)
        .unwrap();
    let state = globals.controller_prelude.as_ref().unwrap();
    assert_eq!(
        (
            state.conditional_ticks,
            state.action_ticks,
            state.secondary_ticks
        ),
        (0, 0, 0)
    );
    assert_eq!(globals.selected_action_inhibition, Some(0));
}

#[test]
fn the_pending_action_flag_needs_the_initializer_and_outlives_the_preliminary_halves() {
    let mut globals = controller_globals();
    assert!(globals.raise_player_pending_action().is_err());
    globals.initialize_player_controller();
    assert!(!globals.player_pending_action());
    globals.raise_player_pending_action().unwrap();
    globals
        .begin_player_controller(1, JumpMotion::NONE, JumpMotion::NONE)
        .unwrap();
    globals.finish_player_controller(1).unwrap();
    assert!(globals.player_pending_action());
    globals.initialize_player_controller();
    assert!(!globals.player_pending_action());
}

#[test]
fn dialogue_mode_requires_fresh_session_initialization() {
    assert_eq!(GameplayGlobals::default().dialogue_state(), None);
    assert_eq!(GameplayGlobals::new_session().dialogue_state(), Some(0));
}

#[test]
fn pending_action_precedes_unconditional_timers_and_death_admission_precedes_idle() {
    let mut globals = controller_globals();
    globals.initialize_player_controller();
    globals.advance_player_idle_clock(13);
    globals
        .selected_health
        .as_mut()
        .unwrap()
        .set_hit_inhibited(true);
    let state = globals.controller_prelude.as_mut().unwrap();
    state.pending_action = true;
    state.override_group = 74;
    state.conditional_ticks = 9;
    state.action_ticks = 9;
    state.secondary_ticks = 9;
    assert!(
        globals
            .prepare_player_controller(4, JumpMotion::NONE, JumpMotion::NONE, 0)
            .unwrap_err()
            .to_string()
            .contains("action 74")
    );
    let state = globals.controller_prelude.as_ref().unwrap();
    assert_eq!(
        (
            state.conditional_ticks,
            state.action_ticks,
            state.secondary_ticks
        ),
        (5, 9, 9)
    );
    assert!(
        globals
            .prepare_player_controller(4, JumpMotion::NONE, JumpMotion::NONE, 1)
            .unwrap()
    );
    let state = globals.controller_prelude.as_ref().unwrap();
    assert_eq!(
        (
            state.conditional_ticks,
            state.action_ticks,
            state.secondary_ticks
        ),
        (1, 5, 5)
    );
    assert_eq!(globals.player_idle_counter(), Some(13));
    globals.initialize_player_controller();
    globals
        .prepare_player_controller(4, JumpMotion::NONE, JumpMotion::NONE, 0)
        .unwrap();
    assert_eq!(globals.player_idle_counter(), Some(13));
}

#[test]
fn sound_inhibition_is_sampled_before_pending_action_failure() {
    let mut globals = controller_globals();
    globals.initialize_player_controller();
    assert!(
        !globals
            .sound_maintenance
            .advance(1400, &mut |_| Ok(()))
            .unwrap()
    );
    globals.menu_state = 2;
    globals.controller_prelude.as_mut().unwrap().pending_action = true;
    assert!(
        globals
            .prepare_player_controller(1, JumpMotion::NONE, JumpMotion::NONE, 0)
            .is_err()
    );
    assert!(
        !globals
            .sound_maintenance
            .advance(1, &mut |_| {
                panic!("inhibited timer reset after pending action failure")
            })
            .unwrap()
    );
    globals.menu_state = 0;
    globals.controller_prelude.as_mut().unwrap().pending_action = false;
    globals
        .prepare_player_controller(1, JumpMotion::NONE, JumpMotion::NONE, 0)
        .unwrap();
    let mut stages = 0;
    assert!(
        globals
            .sound_maintenance
            .advance(1, &mut |_| {
                stages += 1;
                Ok(())
            })
            .unwrap()
    );
    assert_eq!(stages, 4);
}

#[test]
fn idle_reset_precedes_lockout_and_requests_preserve_thresholds_and_rng() {
    let mut globals = GameplayGlobals::default();
    let mut random = EngineRandom::from_state(5);
    assert!(
        globals
            .prepare_player_idle(false, Some(AnimationGroup::PANIC), 100, &mut random)
            .is_err()
    );
    globals.lockout_player(2);
    assert_eq!(
        globals
            .prepare_player_idle(false, Some(AnimationGroup::WALK), 100, &mut random)
            .unwrap(),
        None
    );
    assert_eq!(globals.player_idle_counter(), Some(0));
    globals.advance_player_idle_clock(1);
    assert_eq!(
        globals
            .prepare_player_idle(false, None, 100, &mut random)
            .unwrap(),
        None
    );
    assert_eq!(globals.player_idle_counter(), Some(0));
    globals.advance_player_idle_clock(13);
    assert_eq!(
        globals
            .prepare_player_idle(false, Some(AnimationGroup::PANIC), 100, &mut random)
            .unwrap(),
        None
    );
    assert_eq!(globals.player_idle_counter(), Some(13));
    assert_eq!(random.state(), 5);
    globals.lockout_player(0);
    globals.begin_topic_menu();
    assert_eq!(
        globals
            .prepare_player_idle(false, Some(AnimationGroup::PANIC), 100, &mut random)
            .unwrap(),
        Some(AnimationGroup::IDLE2)
    );
    assert_eq!(random.state(), 2701728395);
    assert_eq!(globals.player_idle_counter(), Some(-1));
    assert_eq!(globals.menu_state(), 1);
    globals.advance_player_idle_clock(5);
    assert_eq!(
        globals
            .prepare_player_idle(false, Some(AnimationGroup::PANIC), 39, &mut random)
            .unwrap(),
        None
    );
    globals.advance_player_idle_clock(1);
    assert_eq!(
        globals
            .prepare_player_idle(false, Some(AnimationGroup::PANIC), 39, &mut random)
            .unwrap(),
        Some(AnimationGroup::IDLE_HURT)
    );
    assert_eq!(random.state(), 2701728395);
    assert_eq!(globals.player_idle_counter(), Some(-1));
    assert_eq!(
        globals
            .prepare_player_idle(true, Some(AnimationGroup::PANIC), 39, &mut random)
            .unwrap(),
        None
    );
    assert_eq!(globals.player_idle_counter(), Some(0));
}
