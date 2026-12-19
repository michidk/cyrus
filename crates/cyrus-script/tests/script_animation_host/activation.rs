//! Activation contracts.
use super::*;

#[test]
fn routed_torch_predicates_use_receiver_action_then_animation_without_mutation() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{ScriptClock, ScriptHud, ScriptInputs, WorldSnapshotSources};
    for (native, expected_states) in [
        (Native::IsLightingTorch, [0, 1, 0]),
        (Native::IsUnlightingTorch, [0, 0, 1]),
        (Native::IsLightingOrUnlighting, [0, 1, 1]),
    ] {
        for (action_index, action) in [0, 33, 34].into_iter().enumerate() {
            for group in [1, 149, 150] {
                for gate in 0..4 {
                    let mut scripts = scripts(vec![
                        Operation::Assign {
                            destination: Place::Flag { index: 0 },
                            formula: Formula {
                                first: Value::Call {
                                    call: Box::new(Call {
                                        function_id: 3,
                                        kind: CallKind::Function,
                                        target: Object::Named { string: 0 },
                                        function: native,
                                        arguments: vec![],
                                    }),
                                },
                                rest: vec![],
                            },
                        },
                        Operation::End { target: 0 },
                    ]);
                    scripts.definition.functions.push(Function {
                        name: native,
                        param_count: 0,
                        kind: CallKind::Function,
                    });
                    scripts.definition.references = vec![cyrus_soup::Property::ExtraFlag];
                    scripts.actors.get_mut("OTHER").unwrap().program.steps = BTreeMap::from([
                        (
                            0,
                            Step {
                                next: 1,
                                operation: Operation::Assign {
                                    destination: Place::Property {
                                        object: Object::Me,
                                        reference: 0,
                                    },
                                    formula: Formula {
                                        first: Value::Integer { value: action },
                                        rest: vec![],
                                    },
                                },
                            },
                        ),
                        (
                            1,
                            Step {
                                next: 2,
                                operation: Operation::End { target: 0 },
                            },
                        ),
                    ]);
                    scripts.content_id = scripts.content_identity().unwrap();
                    let mut animation = animations(&scripts, false);
                    animation.metadata["actors"][1]["animation_groups"] = json!([{
                        "group_index":group,"anim_type":0,"anim_id":1,
                        "commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]
                    }]);
                    let mut world = ScriptWorld::prepare(&scripts, 7).unwrap();
                    world.prepare_spatial().unwrap();
                    let receiver = world.id(1).unwrap();
                    stage(&mut world, receiver, BODY);
                    assert!(world.actors()[1].failure().is_none());
                    if gate != 2 {
                        let receiver = world.id(1).unwrap();
                        world
                            .bind_animation(receiver, &animation, AnimationGroup::from_index(group))
                            .unwrap();
                        stage(&mut world, receiver, ScriptStage::Animation);
                    }
                    let collision = Default::default();
                    let sources = WorldSnapshotSources {
                        identity_memo: None,
                        effects: None,
                        player: None,
                        scripts: &scripts,
                        animations: &animation,
                        collision: &collision,
                    };
                    let before =
                        serde_json::to_value(world.snapshot(&sources).unwrap()).unwrap()["actors"]
                            [1]
                        .clone();
                    let hud = ScriptHud::default();
                    if gate != 1 {
                        hud.configure(&inventory_fixture(&[(1, 1)]), &Preferences::default());
                    }
                    world
                        .advance(
                            world.id(0).unwrap(),
                            BODY,
                            ScriptInputs {
                                hud: Some(&hud),
                                clock: ScriptClock::nominal(1),
                                shell_execution: (gate != 1 && gate != 2).then_some(gate == 3),
                                ..Default::default()
                            },
                            None,
                            None,
                            30,
                        )
                        .unwrap();
                    assert!(
                        world.actors()[0].failure().is_none(),
                        "{native}, action {action}, group {group}, gate {gate}: {:?}",
                        world.actors()[0].failure()
                    );
                    let animation_match = match native {
                        Native::IsLightingTorch => group == 149,
                        Native::IsUnlightingTorch => group == 150,
                        _ => group == 149 || group == 150,
                    };
                    let expected = if gate == 0 {
                        i32::from(expected_states[action_index] != 0 || animation_match)
                    } else {
                        0
                    };
                    assert_eq!(
                        world.flags(),
                        [expected],
                        "{native}, action {action}, group {group}, gate {gate}"
                    );
                    assert_eq!(
                        serde_json::to_value(world.snapshot(&sources).unwrap()).unwrap()["actors"]
                            [1],
                        before,
                        "query mutated receiver"
                    );
                }
            }
        }
    }
}

#[test]
fn routed_activation_retains_receiver_owner_and_prompt_until_drawn() {
    use cyrus_script::script::ActivationOverlay;
    let (mut world, inputs) = activation_world(Native::Activate);
    activate_world(&mut world, &inputs);
    assert_eq!(world.flags(), [1]);
    assert_eq!(world.activation().owner(), Some(world.id(1).unwrap()));
    assert_eq!(world.activation().prompt(), Some("Open"));
    assert_eq!(
        world.activation_overlay(&inputs, 22, false, 24).unwrap(),
        ActivationOverlay::Hidden
    );
    assert_eq!(world.activation().prompt(), Some("Open"));
    assert_eq!(world.activation().shown_prompt(), None);
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Prompt("Open".into())
    );
    assert_eq!(world.activation().prompt(), None);
    assert_eq!(world.activation().shown_prompt(), Some("Open"));
    activate_world(&mut world, &inputs);
    assert_eq!(world.flags(), [1], "the existing owner may activate again");
    // Deactivation on the caller clears holdoff but cannot release a foreign owner.
    world
        .advance(
            world.id(0).unwrap(),
            BODY,
            Default::default(),
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.activation().owner(), Some(world.id(1).unwrap()));
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Prompt("Open".into())
    );
    world
        .advance(
            world.id(1).unwrap(),
            BODY,
            Default::default(),
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.activation().owner(), None);
}

#[test]
fn end_releases_only_its_activation_owner_without_consuming_prompt_or_holdoff() {
    use cyrus_script::script::ActivationOverlay;
    let (mut world, inputs) = activation_world(Native::Activate);
    activate_world(&mut world, &inputs);
    let owner = world.id(1).unwrap();
    assert_eq!(
        world.activation().owner(),
        Some(owner),
        "the caller's End preserves a foreign owner"
    );
    world
        .advance(
            owner,
            ScriptStage::Body(Thread::Interrupt),
            cyrus_script::script::ScriptInputs {
                activation: Some(&inputs),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.activation().owner(), None);
    assert_eq!(world.activation().prompt(), Some("Open"));
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Hidden
    );
    assert_eq!(
        world.activation_overlay(&inputs, 22, false, 24).unwrap(),
        ActivationOverlay::Hidden
    );
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Prompt("Open".into())
    );
    activate_world(&mut world, &inputs);
    assert_eq!(world.flags(), [1], "activation remains available after End");
    assert_eq!(world.activation().owner(), Some(owner));
}

#[test]
fn activation_requires_receiver_eligibility_and_matching_torch_state() {
    for (function, burning, expected) in [
        (Native::Activate, 0, 1),
        (Native::Activate, 1, 0),
        (Native::TorchActivate, 0, 0),
        (Native::TorchActivate, 1, 1),
    ] {
        let (mut world, mut inputs) = activation_world(function);
        inputs.actors.get_mut(&2).unwrap().torch_burning = burning;
        activate_world(&mut world, &inputs);
        assert_eq!(world.flags(), [expected], "{function} burning={burning}");
    }
    for state in [
        LivingState::TURNING_TO_HIGH_LEDGE,
        LivingState::ENTERING_LEDGE,
    ] {
        let (mut world, mut inputs) = activation_world(Native::Activate);
        inputs.actors.get_mut(&1).unwrap().state = state;
        activate_world(&mut world, &inputs);
        assert_eq!(world.flags(), [0]);
        assert_eq!(world.activation().prompt(), None);
    }
    let (mut world, mut inputs) = activation_world(Native::Activate);
    inputs.actors.get_mut(&0).unwrap().on_rope = true;
    inputs.actors.get_mut(&2).unwrap().on_rope = true;
    activate_world(&mut world, &inputs);
    assert_eq!(
        world.flags(),
        [1],
        "rope admission uses the receiver, not caller or player"
    );
    assert_eq!(
        world.activation_overlay(&inputs, 22, false, 24).unwrap(),
        cyrus_script::script::ActivationOverlay::Hidden
    );
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        cyrus_script::script::ActivationOverlay::Hidden
    );
    assert_eq!(world.activation().prompt(), Some("Open"));
}

#[test]
fn missing_activation_labels_do_not_claim_owner_and_stale_inputs_fail_before_execution() {
    let (mut world, mut inputs) = activation_world(Native::Activate);
    inputs.labels.clear();
    activate_world(&mut world, &inputs);
    assert_eq!(world.flags(), [0]);
    assert_eq!(world.activation().owner(), None);
    assert_eq!(world.activation().prompt(), None);
    let (mut world, mut inputs) = activation_world(Native::Activate);
    inputs.player.generation += 1;
    assert!(
        world
            .advance(
                world.id(0).unwrap(),
                ScriptStage::Body(Thread::Interrupt),
                cyrus_script::script::ScriptInputs {
                    activation: Some(&inputs),
                    ..Default::default()
                },
                None,
                None,
                30
            )
            .is_err()
    );
    assert!(world.actors()[0].failure().is_none());
    assert_eq!(world.activation().owner(), None);
}

#[test]
fn activation_shared_and_weapon_gates_reject_without_claiming_a_prompt() {
    for gate in 0..11 {
        let (mut world, mut inputs) = activation_world(Native::Activate);
        match gate {
            0 => inputs.lockout = 1,
            1 => inputs.dialogue_open = true,
            2 => inputs.lineup_result = 1,
            3 => inputs.actors.get_mut(&1).unwrap().on_rope = true,
            4 => inputs.actors.get_mut(&2).unwrap().state = LivingState::DRAWING_SWORD,
            5 => inputs.actors.get_mut(&2).unwrap().state = LivingState::SHEATHING_SWORD,
            6 => {
                inputs
                    .actors
                    .get_mut(&2)
                    .unwrap()
                    .animation
                    .as_mut()
                    .unwrap()
                    .group = Some(AnimationGroup::DRAW_SWORD)
            }
            7 => {
                inputs
                    .actors
                    .get_mut(&2)
                    .unwrap()
                    .animation
                    .as_mut()
                    .unwrap()
                    .group = Some(AnimationGroup::SHEATH_SWORD)
            }
            8 => {
                let player = inputs.actors.get_mut(&2).unwrap();
                player.weapon_assigned = true;
                player.weapon_drawn = true;
            }
            9 => inputs.actors.get_mut(&1).unwrap().state = LivingState::TURNING_TO_HIGH_LEDGE,
            10 => inputs.actors.get_mut(&1).unwrap().state = LivingState::ENTERING_LEDGE,
            _ => unreachable!(),
        }
        activate_world(&mut world, &inputs);
        assert_eq!(world.flags(), [0], "gate {gate}");
        assert_eq!(world.activation().owner(), None, "gate {gate}");
        assert_eq!(world.activation().prompt(), None, "gate {gate}");
    }
    for gate in 0..5 {
        let (mut world, mut inputs) = activation_world(Native::Activate);
        inputs.actors.get_mut(&2).unwrap().state = LivingState::DRAWING_SWORD;
        match gate {
            0 => inputs.item_system_ready = false,
            1 => inputs.shell_execution = true,
            2 => inputs.actors.get_mut(&2).unwrap().animation = None,
            3 => {
                inputs.actors.get_mut(&2).unwrap().state = LivingState::ORDINARY;
                inputs.lockout = 257;
            }
            4 => {
                inputs.actors.get_mut(&2).unwrap().state = LivingState::ORDINARY;
                inputs.actors.get_mut(&1).unwrap().state = LivingState::DRAWING_SWORD;
            }
            _ => unreachable!(),
        }
        activate_world(&mut world, &inputs);
        assert_eq!(world.flags(), [1], "admitted gate {gate}");
    }
}

#[test]
fn activation_prompt_waits_for_presentation_and_override_zero_crossings() {
    use cyrus_script::script::ActivationOverlay;
    let (mut world, mut inputs) = activation_world(Native::Activate);
    activate_world(&mut world, &inputs);
    inputs.lockout = 1;
    assert_eq!(
        world.activation_overlay(&inputs, 100, false, 24).unwrap(),
        ActivationOverlay::Hidden
    );
    inputs.lockout = 0;
    assert_eq!(
        world.activation_overlay(&inputs, 22, false, 24).unwrap(),
        ActivationOverlay::Hidden
    );
    for gate in 0..5 {
        inputs.dialogue_open = gate == 0;
        inputs.render_disabled = gate == 1;
        let player = inputs.actors.get_mut(&2).unwrap();
        player.on_rope = gate == 2;
        player.state = if gate == 3 {
            LivingState::TURNING_TO_HIGH_LEDGE
        } else {
            LivingState::ORDINARY
        };
        player.water_state = if gate == 4 {
            Surface::SCAPEDEEPWATER
        } else {
            Surface::UNKNOWN
        };
        assert_eq!(
            world.activation_overlay(&inputs, 0, false, 24).unwrap(),
            ActivationOverlay::Hidden
        );
        assert_eq!(world.activation().prompt(), Some("Open"));
    }
    inputs.actors.get_mut(&2).unwrap().water_state = Surface::UNKNOWN;
    assert_eq!(
        world.activation_overlay(&inputs, 0, true, 24).unwrap(),
        ActivationOverlay::Prompt("Open".into())
    );
    inputs.use_held = false;
    activate_world(&mut world, &inputs);
    assert_eq!(world.flags(), [0]);
    assert_eq!(
        world.activation_overlay(&inputs, 24, true, 24).unwrap(),
        ActivationOverlay::Item {
            visible: true,
            cycle_allowed: true
        }
    );
    assert_eq!(world.activation().prompt(), Some("Open"));
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Prompt("Open".into())
    );
    let (fresh, _) = activation_world(Native::Activate);
    assert_eq!(fresh.activation().owner(), None);
    assert_eq!(fresh.activation().prompt(), None);
}

#[test]
fn activation_reads_player_and_receiver_attributes_with_weapon_override() {
    for (player_type, special, holding, expected) in [(1, 0, 0, 0), (1, 1, 0, 1), (0, 0, 1, 0)] {
        let (mut world, mut inputs) = activation_world_with_attributes(
            Native::Activate,
            Attributes::from([(Attribute::SpecialActivate, special)]),
            Attributes::from([
                (Attribute::PlayerType, player_type),
                (Attribute::HoldingWeapon, holding),
            ]),
        );
        inputs.item_system_ready = false;
        inputs.shell_execution = true;
        inputs.actors.get_mut(&2).unwrap().animation = None;
        activate_world(&mut world, &inputs);
        assert_eq!(world.flags(), [expected]);
    }
}

#[test]
fn activation_owner_blocks_a_different_receiver_until_its_end() {
    let (mut world, inputs) = activation_world(Native::Activate);
    activate_world(&mut world, &inputs);
    world.activation_overlay(&inputs, 22, false, 24).unwrap();
    world.activation_overlay(&inputs, 0, false, 24).unwrap();
    assert_eq!(world.activation().owner(), Some(world.id(1).unwrap()));
    world
        .advance(
            world.id(1).unwrap(),
            ScriptStage::Body(Thread::Interrupt),
            cyrus_script::script::ScriptInputs {
                activation: Some(&inputs),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.flags(), [0]);
    assert_eq!(world.activation().owner(), None);
    assert_eq!(world.activation().prompt(), None);
}

#[test]
fn activation_item_path_keeps_rendering_and_weapon_cycling_gates_separate() {
    use cyrus_script::script::ActivationOverlay;
    let (mut world, mut inputs) = activation_world(Native::Activate);
    inputs.render_disabled = true;
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Item {
            visible: false,
            cycle_allowed: true
        }
    );
    let player = inputs.actors.get_mut(&2).unwrap();
    player.weapon_assigned = true;
    player.weapon_drawn = true;
    inputs.render_disabled = false;
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Item {
            visible: true,
            cycle_allowed: false
        }
    );
    inputs.item_system_ready = false;
    assert_eq!(
        world.activation_overlay(&inputs, 0, false, 24).unwrap(),
        ActivationOverlay::Hidden
    );
}

#[test]
fn empty_rtx_text_still_activates_an_existing_entry() {
    let (mut world, mut inputs) = activation_world(Native::Activate);
    inputs.labels.insert("#opn".into(), String::new());
    activate_world(&mut world, &inputs);
    assert_eq!(world.flags(), [1]);
    assert_eq!(world.activation().prompt(), Some(""));
    assert_eq!(world.activation().owner(), Some(world.id(1).unwrap()));
}

#[test]
fn activation_distinguishes_animation_state_from_its_current_group() {
    use cyrus_script::script::{ActivationAnimation, ScriptClock, ScriptInputs};
    for (state, armed) in [
        (LivingState::DRAWING_SWORD, false),
        (LivingState::SHEATHING_SWORD, false),
        (LivingState::ORDINARY, true),
    ] {
        for (present, bound) in [(false, false), (true, false), (false, true)] {
            let (mut world, mut inputs) = activation_world(Native::Activate);
            let player = inputs.actors.get_mut(&inputs.player.index).unwrap();
            player.state = state;
            player.weapon_assigned = armed;
            player.weapon_drawn = armed;
            player.animation = present.then_some(ActivationAnimation { group: None });
            if bound {
                let data = Animations {
                    version: 2,
                    world: world.world,
                    sections: BTreeMap::new(),
                    models: BTreeMap::new(),
                    unsupported: BTreeMap::new(),
                    metadata: json!({
                        "script_content_id": world.content_id,
                        "actors": [{"script_name": "CYRUS", "animation_groups": []}]
                    }),
                };
                world
                    .bind_animation(inputs.player, &data, AnimationGroup::PANIC)
                    .unwrap();
            }
            world
                .advance(
                    world.id(0).unwrap(),
                    ScriptStage::Body(Thread::Interrupt),
                    ScriptInputs {
                        activation: Some(&inputs),
                        clock: ScriptClock {
                            nominal_ticks: Some(0),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    None,
                    None,
                    30,
                )
                .unwrap();
            let admitted = !present && !bound;
            assert_eq!(
                world.flags(),
                [i32::from(admitted)],
                "state={state}, armed={armed}, present={present}, bound={bound}"
            );
            assert_eq!(world.activation().prompt(), admitted.then_some("Open"));
            assert_eq!(
                world.activation().owner(),
                admitted.then(|| world.id(1).unwrap())
            );
        }
    }
}

#[test]
fn ordinary_activation_uses_live_player_and_installed_text_without_inspection_inputs() {
    use cyrus_script::script::{ActivationOverlay, PlayerInputs, ScriptClock, ScriptInputs};
    let (mut world, hud) = ordinary_activation_fixture(Native::Activate, false);
    let call = |world: &mut ScriptWorld, held| {
        world.advance(
            world.id(0).unwrap(),
            ScriptStage::Body(Thread::Interrupt),
            ScriptInputs {
                hud: Some(&hud),
                player: PlayerInputs {
                    activation_use_held: Some(held),
                    ..Default::default()
                },
                clock: ScriptClock {
                    nominal_ticks: Some(0),
                    ..Default::default()
                },
                shell_execution: Some(false),
                ..Default::default()
            },
            None,
            None,
            30,
        )
    };
    let error = call(&mut world, false).unwrap_err();
    assert!(format!("{error:#}").contains("player-lineup result unavailable"));
    assert_eq!(world.activation().owner(), None);
    let (mut world, _) = ordinary_activation_fixture(Native::Activate, true);
    let player = world.id(2).unwrap();
    call(&mut world, false).unwrap();
    assert_eq!(world.flags(), [0]);
    assert_eq!(world.activation().owner(), None);
    world.set_actor_surface(player, Surface::DEEPWATER).unwrap();
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 0, false, 24)
            .unwrap(),
        ActivationOverlay::Hidden
    );
    world.set_actor_surface(player, Surface::UNKNOWN).unwrap();
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 0, false, 24)
            .unwrap(),
        ActivationOverlay::Prompt("Installed open".into())
    );
    world.globals_mut().begin_topic_menu();
    call(&mut world, true).unwrap();
    assert_eq!(world.flags(), [0]);
    assert_eq!(world.activation().owner(), None);
    world.globals_mut().end_topic_menu();
    call(&mut world, true).unwrap();
    assert_eq!(world.flags(), [1]);
    assert_eq!(world.activation().owner(), Some(world.id(1).unwrap()));
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 21, false, 24)
            .unwrap(),
        ActivationOverlay::Hidden
    );
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 1, false, 24)
            .unwrap(),
        ActivationOverlay::Hidden
    );
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 0, false, 24)
            .unwrap(),
        ActivationOverlay::Prompt("Installed open".into())
    );
}

#[test]
fn unsupported_lineup_invalidates_ordinary_activation_admission() {
    let (mut world, hud) = ordinary_activation_fixture(Native::PlayerLineUp, true);
    assert!(
        world
            .ordinary_activation_overlay(&hud, 0, false, 24)
            .is_ok()
    );
    let error = world
        .advance(
            world.id(0).unwrap(),
            ScriptStage::Body(Thread::Interrupt),
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock {
                    nominal_ticks: Some(0),
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap_err();
    // A function-encoded call is not the installed task encoding; the native fails and leaves
    // the shared result unknown.
    assert!(
        format!("{error:#}").contains("PlayerLineUp requires task encoding"),
        "{error:#}"
    );
    let error = world
        .ordinary_activation_overlay(&hud, 0, false, 24)
        .unwrap_err();
    assert!(format!("{error:#}").contains("player-lineup result unavailable"));
    assert_eq!(world.activation().prompt(), None);
    assert_eq!(world.activation().owner(), None);
}
