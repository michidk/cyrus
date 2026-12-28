//! Tests for `weapon`.
use super::*;
use crate::script::MotionDirection;
use crate::script::registry::{ActorControlState, ScriptActor, ScriptActorSource, ScriptAnimation};

fn actor() -> ScriptActor {
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: 7,
        metadata: serde_json::json!({"actors":[{"script_name":"CYRUS",
        "animation_groups":([0, 91, 129].map(|group| serde_json::json!({
            "group_index":group,"anim_id":1,"anim_type":0,
            "commands":[{"opcode":0,"frame_reference":10},{"opcode":0,"frame_reference":11},{"opcode":2,"value":0}]
        })))}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    ScriptActor {
        message_read: 0,
        broadcast_index: 0,
        source: ScriptActorSource::Player,
        runtime_identifier: None,
        namespace: None,
        native_hook: None,
        combat_taunts: vec![],
        runtime: None,
        pool_offsets: None,
        created_retired: false,
        unavailable: None,
        attributes: cyrus_soup::Attributes::default(),
        surface: Some(Surface::UNKNOWN),
        control: Some(ActorControlState {
            combat: Some(Default::default()),
            ..Default::default()
        }),
        model: Default::default(),
        collision: None,
        player_movement: None,
        light: None,
        flat: None,
        location_offsets: vec![],
        tasks: Default::default(),
        native_commands: Default::default(),
        unprepared_animation_default: 0,
        animation: Some(ScriptAnimation {
            playback: cyrus_world::animation::ActorAnimation::from_asset(
                &data,
                "CYRUS",
                AnimationGroup::PANIC,
            )
            .unwrap(),
            frame: None,
        }),
        animation_failure: None,
        update_failure: None,
    }
}

fn weapon_hud() -> crate::script::ScriptHud {
    let data = cyrus_assets::hud::HudAsset {
        labels: Default::default(),
        images: vec![],
        candle_mode: 0,
        candle: [0; 2],
        candle_size: [0; 2],
        pickup: [0; 2],
        prompt: [0; 2],
        override_ticks: 0,
        compass: [0; 2],
        compass_size: [0; 2],
        world_compass: Default::default(),
        powerup_slots: [[0; 2]; 2],
        powerup_sizes: vec![],
        logbook: [0; 2],
        logbook_size: [0; 2],
        walk_mode: false,
        auto_defend: false,
        notices: Default::default(),
        inventory: [(
            1,
            cyrus_assets::hud::InventoryItem {
                weapon: true,
                ..Default::default()
            },
        )]
        .into(),
        start_items: vec![],
        items: vec![],
        selected: None,
        bindings: [0; 15],
        font: Default::default(),
        text_style: [0; 2].into(),
        player_text_style: [0; 2].into(),
        used_text_style: [0; 2].into(),
        torch_time: None,
        inventory_screen: Default::default(),
        island_map: Default::default(),
    };
    let hud = crate::script::ScriptHud::default();
    hud.configure(&data, &cyrus_game::preferences::Preferences::default());
    hud
}

#[test]
fn equipped_weapon_transitions_use_progress_threshold_and_preserve_companion() {
    let hud = weapon_hud();
    let id = ScriptActorId {
        generation: 1,
        index: 0,
    };
    for state in [LivingState::DRAWING_SWORD, LivingState::SHEATHING_SWORD] {
        for threshold in [0, 1, 2, 255] {
            let mut actor = actor();
            actor.attributes[Attribute::Weapon] = 1;
            actor.attributes[Attribute::SheathFrame] = threshold;
            actor.attributes[Attribute::DrawFrame] = threshold;
            let group = if state == LivingState::DRAWING_SWORD {
                91
            } else {
                129
            };
            let animation = actor.animation.as_mut().unwrap();
            animation
                .playback
                .force_request(AnimationGroup::from_index(group), 0, 0)
                .unwrap();
            for _ in 0..256 {
                if animation.playback.frame_wait_state().unwrap().2 == 1 {
                    break;
                }
                animation.playback.advance(1).unwrap();
            }
            assert_eq!(animation.playback.frame_wait_state().unwrap().2, 1);
            animation
                .playback
                .request(AnimationGroup::from_index(group), 0, 0)
                .unwrap();
            let control = actor.control.as_mut().unwrap();
            control.living_state = state;
            control.rope_wait = 7;
            control.weapon_drawn = state == LivingState::SHEATHING_SWORD;
            let mut globals = Default::default();
            CombatReceiver::new(&mut actor, &mut globals, 7, id, None)
                .unwrap()
                .update_weapon_transition(
                    WeaponInputs {
                        selected_player: id,
                        item_system_ready: true,
                        shell_execution: false,
                    },
                    &hud,
                    0,
                    &mut |_, _| anyhow::bail!("unexpected transition sound"),
                )
                .unwrap();
            let control = actor.control.as_ref().unwrap();
            assert_eq!(
                control.living_state,
                if threshold <= 1 {
                    LivingState::ORDINARY
                } else {
                    state
                }
            );
            assert_eq!(
                control.weapon_drawn,
                if threshold <= 1 {
                    state == LivingState::DRAWING_SWORD
                } else {
                    state == LivingState::SHEATHING_SWORD
                }
            );
            assert_eq!(control.rope_wait, 7);
            let playback = &actor.animation.as_ref().unwrap().playback;
            assert_eq!(
                playback.current_group(),
                Some(AnimationGroup::from_index(group))
            );
            assert_eq!(playback.frame_wait_state().unwrap().2, 1);
            assert_eq!(
                playback.pending_group(),
                if state == LivingState::SHEATHING_SWORD && threshold <= 1 {
                    None
                } else {
                    Some(AnimationGroup::from_index(group))
                }
            );
        }
    }
}

#[test]
fn newly_requested_sheath_waits_for_the_next_model_pass() {
    let hud = weapon_hud();
    let id = ScriptActorId {
        generation: 1,
        index: 0,
    };
    let mut actor = actor();
    actor.attributes[Attribute::Weapon] = 1;
    actor.attributes[Attribute::SheathFrame] = 0;
    let control = actor.control.as_mut().unwrap();
    control.living_state = LivingState::SHEATHING_SWORD;
    control.weapon_drawn = true;
    control.rope_wait = 7;
    let mut globals = Default::default();
    let mut receiver = CombatReceiver::new(&mut actor, &mut globals, 7, id, None).unwrap();
    let inputs = WeaponInputs {
        selected_player: id,
        item_system_ready: true,
        shell_execution: false,
    };
    receiver
        .update_weapon_transition(inputs, &hud, 0, &mut |_, _| Ok(()))
        .unwrap();
    let control = receiver.actor.control.as_ref().unwrap();
    assert_eq!(
        (
            control.living_state,
            control.weapon_drawn,
            control.rope_wait
        ),
        (LivingState::SHEATHING_SWORD, true, 7)
    );
    assert_eq!(
        receiver
            .actor
            .animation
            .as_ref()
            .unwrap()
            .playback
            .current_group(),
        Some(AnimationGroup::SHEATH_SWORD)
    );
    receiver
        .update_weapon_transition(inputs, &hud, 0, &mut |_, _| Ok(()))
        .unwrap();
    let control = receiver.actor.control.as_ref().unwrap();
    assert_eq!(
        (
            control.living_state,
            control.weapon_drawn,
            control.rope_wait
        ),
        (LivingState::ORDINARY, false, 7)
    );
}

#[test]
fn an_actor_that_always_holds_its_weapon_keeps_it_drawn() {
    let hud = weapon_hud();
    let id = ScriptActorId {
        generation: 1,
        index: 0,
    };
    let inputs = WeaponInputs {
        selected_player: id,
        item_system_ready: true,
        shell_execution: false,
    };
    // (`attr_weapon`, combat state, living state) -> (drawn, living state, `attr_holding_weapon`, `attr_weapon`)
    for (weapon, combat, living, expected) in [
        (
            1,
            true,
            LivingState::ORDINARY,
            (true, LivingState::ORDINARY, 1, 1),
        ),
        (
            1,
            true,
            LivingState::DRAWING_SWORD,
            (true, LivingState::ORDINARY, 1, 1),
        ),
        (
            1,
            true,
            LivingState::SHEATHING_SWORD,
            (true, LivingState::ORDINARY, 1, 1),
        ),
        (
            1,
            false,
            LivingState::ORDINARY,
            (false, LivingState::ORDINARY, 1, 1),
        ),
    ] {
        let mut actor = actor();
        actor.attributes[Attribute::HoldingWeapon] = 1;
        actor.attributes[Attribute::Weapon] = weapon;
        let control = actor.control.as_mut().unwrap();
        control.living_state = living;
        if !combat {
            control.combat = None;
        }
        let mut globals = Default::default();
        let mut receiver = CombatReceiver::new(&mut actor, &mut globals, 7, id, None).unwrap();
        receiver
            .update_weapon_transition(inputs, &hud, 0, &mut |_, _| Ok(()))
            .unwrap();
        let actor = &*receiver.actor;
        let control = actor.control.as_ref().unwrap();
        assert_eq!(
            (
                control.weapon_drawn,
                control.living_state,
                actor.attributes[Attribute::HoldingWeapon],
                actor.attributes[Attribute::Weapon]
            ),
            expected
        );
    }
    // A missing weapon item clears the holding attributes and the transition then fails.
    let mut actor = actor();
    actor.attributes[Attribute::HoldingWeapon] = 1;
    actor.attributes[Attribute::Weapon] = 0;
    let mut globals = Default::default();
    let mut receiver = CombatReceiver::new(&mut actor, &mut globals, 7, id, None).unwrap();
    assert!(
        receiver
            .update_weapon_transition(inputs, &hud, 0, &mut |_, _| Ok(()))
            .is_err()
    );
    assert_eq!(
        (
            receiver.actor.attributes[Attribute::HoldingWeapon],
            receiver.actor.attributes[Attribute::Weapon]
        ),
        (0, 0)
    );
}

#[test]
fn weapon_draw_uses_held_item_independently_of_drawn_flag() {
    let id = ScriptActorId {
        generation: 1,
        index: 0,
    };
    for held_item in [None, Some(0), Some(7)] {
        let mut actor = actor();
        actor.attributes[Attribute::Weapon] = 1;
        actor.control.as_mut().unwrap().held_item = held_item;
        let mut globals = Default::default();
        CombatReceiver::new(&mut actor, &mut globals, 7, id, None)
            .unwrap()
            .draw(
                WeaponInputs {
                    selected_player: id,
                    item_system_ready: true,
                    shell_execution: false,
                },
                0,
                &mut |_, _| Ok(()),
            )
            .unwrap();
        assert_eq!(
            actor.control.as_ref().unwrap().living_state,
            if held_item == Some(7) {
                LivingState::ORDINARY
            } else {
                LivingState::DRAWING_SWORD
            }
        );
        assert!(!actor.control.as_ref().unwrap().weapon_drawn);
    }
}
#[test]
fn hand_item_rejects_edges_air_and_drawn_weapons_without_resolving_item() {
    for gate in 0..8 {
        let mut actor = actor();
        let control = actor.control.as_mut().unwrap();
        control.held_item = Some(7);
        match gate {
            0 => control.living_state = LivingState::TURNING_TO_HIGH_LEDGE,
            1 => control.living_state = LivingState::ENTERING_LEDGE,
            2 => control.living_state = LivingState::LANDED_ON_ACTOR,
            3 => control.living_state = LivingState::FALLING_FROM_ACTOR,
            4 => control.falling_state = JumpMotion::STANDING,
            5 => control.slide_flag = 1,
            6 => control.queued_motion = JumpMotion::STANDING,
            7 => {
                control.weapon_drawn = true;
                control.combat_death_default = Some(1);
            }
            _ => unreachable!(),
        }
        actor
            .hand_item(-1, &crate::script::ScriptHud::default(), Some(false))
            .unwrap();
        assert_eq!(
            actor.control.as_ref().unwrap().held_item,
            Some(7),
            "gate {gate}"
        );
    }
}

#[test]
fn combat_weapon_draw_checks_falling_and_queued_state_and_cleanup_preserves_direction() {
    let id = ScriptActorId {
        generation: 1,
        index: 0,
    };
    for (falling, sliding, queued, expected) in [
        (
            JumpMotion::NONE,
            0,
            JumpMotion::NONE,
            LivingState::DRAWING_SWORD,
        ),
        (
            JumpMotion::STANDING,
            0,
            JumpMotion::NONE,
            LivingState::ORDINARY,
        ),
        (
            JumpMotion::NONE,
            1,
            JumpMotion::NONE,
            LivingState::DRAWING_SWORD,
        ),
        (
            JumpMotion::NONE,
            0,
            JumpMotion::STANDING,
            LivingState::ORDINARY,
        ),
    ] {
        let mut actor = actor();
        let control = actor.control.as_mut().unwrap();
        control.falling_state = falling;
        control.slide_flag = sliding;
        control.queued_motion = queued;
        control.motion_direction = MotionDirection::BACKWARD;
        control.rope_wait = 9;
        let mut globals = Default::default();
        let mut receiver = CombatReceiver::new(&mut actor, &mut globals, 7, id, None).unwrap();
        receiver
            .draw(
                WeaponInputs {
                    selected_player: id,
                    item_system_ready: true,
                    shell_execution: false,
                },
                0,
                &mut |_, _| Ok(()),
            )
            .unwrap();
        assert_eq!(
            receiver.actor.control.as_ref().unwrap().living_state,
            expected
        );
        receiver.cleanup(id, 0, &mut |_, _| Ok(())).unwrap();
        let control = receiver.actor.control.as_ref().unwrap();
        assert_eq!(control.motion_direction, MotionDirection::BACKWARD);
        assert_eq!(control.rope_wait, 9);
    }
}
