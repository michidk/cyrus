//! Lockout and location contracts.
use super::*;

#[test]
fn lockout_player_retains_low_word_and_cleans_only_registered_actors() {
    for (value, retained, exact_one) in [
        (1, 1, true),
        (65537, 1, true),
        (-65535, 1, true),
        (0, 0, false),
        (2, 2, false),
        (257, 257, false),
        (-1, 65535, false),
    ] {
        let mut world = lockout_world(value, false);
        assert_eq!(world.globals().lockout(), None);
        world
            .globals_mut()
            .remember_choice("Remembered topic".into());
        let id = world.id(0).unwrap();
        stage(&mut world, id, BODY);
        assert_eq!(world.flags(), [0]);
        assert_eq!(world.globals().lockout(), Some(retained));
        assert_eq!(world.globals().highlighted_choice(), Some(""));
        let actors = world.inspect(0, 4)["actors"].as_array().unwrap().clone();
        assert_eq!(actors[3]["attributes"][117], if exact_one { 1 } else { 0 });
        assert_eq!(actors[0]["attributes"][117], if exact_one { 8 } else { 0 });
        assert_eq!(actors[1]["attributes"][117], if exact_one { 9 } else { 0 });
        assert_eq!(
            actors[2]["attributes"][117], 0,
            "separate object attributes start cleared"
        );
    }
}

#[test]
fn lockout_call_changes_activation_and_overlay_in_the_same_invocation() {
    use cyrus_script::script::ActivationOverlay;
    for (value, caller_lockout, expected_prompt) in [(1, 0, None), (2, 1, Some("Open"))] {
        let mut world = lockout_world(value, true);
        let (_, mut inputs) = activation_world(Native::Activate);
        inputs.player = world.id(3).unwrap();
        inputs.actors.insert(3, inputs.actors[&2]);
        inputs.lockout = caller_lockout;
        inputs.use_held = false;
        let id = world.id(0).unwrap();
        world
            .advance(
                id,
                BODY,
                cyrus_script::script::ScriptInputs {
                    activation: Some(&inputs),
                    ..Default::default()
                },
                None,
                None,
                30,
            )
            .unwrap();
        assert_eq!(world.activation().prompt(), expected_prompt);
        assert_eq!(
            world.activation_overlay(&inputs, 0, false, 24).unwrap(),
            if value == 1 {
                ActivationOverlay::Hidden
            } else {
                ActivationOverlay::Prompt("Open".into())
            }
        );
    }
}

#[test]
fn lockout_clears_prompt_override_only_outside_exact_one() {
    use cyrus_script::script::ActivationOverlay;
    for value in [1, 2, 65536] {
        let mut data = lockout_data(value, false);
        let actor = data.actors.get_mut("ACTOR").unwrap();
        let lockout = actor.program.steps[&0].operation.clone();
        actor.program.entry = 2;
        actor.program.steps = BTreeMap::from([
            (
                0,
                Step {
                    next: 1,
                    operation: Operation::Call {
                        call: Call {
                            function_id: 4,
                            function: Native::Activate,
                            kind: CallKind::Function,
                            target: Object::Me,
                            arguments: vec![Value::Integer {
                                value: i32::from_le_bytes(*b"#OPN"),
                            }],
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
            (
                2,
                Step {
                    next: 3,
                    operation: lockout,
                },
            ),
            (
                3,
                Step {
                    next: 4,
                    operation: Operation::End { target: 2 },
                },
            ),
        ]);
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        let (_, mut inputs) = activation_world(Native::Activate);
        inputs.player = world.id(3).unwrap();
        inputs.actors.insert(3, inputs.actors[&2]);
        inputs.use_held = false;
        let id = world.id(0).unwrap();
        let invoke = |world: &mut ScriptWorld, stage| {
            world
                .advance(
                    id,
                    stage,
                    cyrus_script::script::ScriptInputs {
                        activation: Some(&inputs),
                        ..Default::default()
                    },
                    None,
                    None,
                    30,
                )
                .unwrap()
        };
        invoke(&mut world, ScriptStage::Body(Thread::Interrupt));
        assert_eq!(
            world.activation_overlay(&inputs, 0, true, 24).unwrap(),
            ActivationOverlay::Prompt("Open".into())
        );
        invoke(&mut world, ScriptStage::Body(Thread::Interrupt));
        assert_eq!(world.inspect(0, 0)["activation"]["prompt_override"], 24);
        invoke(&mut world, BODY);
        assert_eq!(
            world.activation().prompt(),
            Some("Open"),
            "lockout clears the timer, not pending prompt text"
        );
        assert_eq!(
            world.inspect(0, 0)["activation"]["prompt_override"],
            if value == 1 { 24 } else { 0 }
        );
        assert_eq!(
            world.activation_overlay(&inputs, 0, false, 24).unwrap(),
            if value == 1 {
                ActivationOverlay::Hidden
            } else {
                ActivationOverlay::Prompt("Open".into())
            }
        );
    }
}

#[test]
fn new_game_applies_lockout_cleanup_before_replacing_the_registry() {
    let mut world = lockout_world(1, false);
    let id = world.id(0).unwrap();
    let sender = world.id(1).unwrap();
    world
        .send_combat_message(sender, id, CombatMessageCode::HIT)
        .unwrap();
    stage(&mut world, id, BODY);
    world
        .globals_mut()
        .remember_choice("Remembered topic".into());
    let mut registry = cyrus_script::script::ScriptActors::default();
    registry.current = Some(world);
    registry.begin_new_game();
    let world = registry.current.as_ref().unwrap();
    assert_eq!(world.globals().lockout(), Some(0));
    assert_eq!(world.globals().highlighted_choice(), Some(""));
    let actors = world.inspect(0, 4)["actors"].as_array().unwrap().clone();
    assert_eq!(actors[0]["attributes"][117], 0);
    assert_eq!(actors[1]["attributes"][117], 0);
    assert_eq!(actors[2]["attributes"][117], 0);
    assert_eq!(actors[3]["attributes"][117], 0);
    assert_eq!(
        registry
            .current
            .as_mut()
            .unwrap()
            .consume_combat_message(id)
            .unwrap(),
        None
    );
}

#[test]
fn location_movement_reaches_target_but_finishes_only_after_duration() {
    let data = location_task_scripts(1, 2);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    for (index, expected) in [341, 682, 1024, 1024].into_iter().enumerate() {
        stage(&mut world, id, if index == 0 { BODY } else { TASKS });
        assert_eq!(world.spatial(id).unwrap().local.position, [expected, 0, 0]);
        assert_eq!(
            world.actors()[0].runtime().unwrap().active_tasks(),
            usize::from(index < 3)
        );
    }
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn location_zero_and_invalid_selectors_use_original_home_after_movement() {
    for selector in [0, -1, 3] {
        let mut data = location_task_scripts(selector, -1);
        data.instances[0].map_position = [10, -3, 7];
        let program = &mut data.actors.get_mut("ACTOR").unwrap().program;
        let mut return_home = program.steps[&0].clone();
        return_home.next = 2;
        let mut leave_home = return_home.clone();
        leave_home.next = 1;
        if let Operation::Call { call } = &mut leave_home.operation {
            call.arguments[0] = Value::Integer { value: 1 };
        }
        program.steps = BTreeMap::from([
            (0, leave_home),
            (1, return_home),
            (
                2,
                Step {
                    next: 3,
                    operation: flag(),
                },
            ),
            (
                3,
                Step {
                    next: 4,
                    operation: Operation::End { target: 0 },
                },
            ),
        ]);
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        stage(&mut world, id, BODY);
        assert_eq!(
            world.spatial(id).unwrap().local.position,
            [3584, -768, 1792]
        );
        stage(&mut world, id, TASKS);
        stage(&mut world, id, BODY);
        assert_eq!(
            world.spatial(id).unwrap().local.position,
            [2560, -768, 1792]
        );
        stage(&mut world, id, TASKS);
        assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    }
}

#[test]
fn location_count_boundary_reports_original_out_of_range_access() {
    let data = location_task_scripts(2, 1);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    let error = world
        .advance(
            id,
            BODY,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock::nominal(1),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("selector equals location count"));
}

#[test]
fn attached_location_motion_reads_effective_pose_but_updates_local_coordinates() {
    let mut data = location_task_scripts(1, 2);
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::Slave] = 1;
    data.actors.get_mut("OTHER").unwrap().attributes[Attribute::Master] = 1;
    data.instances[0].map_position = [110, 0, 0];
    data.instances[1].map_position = [100, 0, 0];
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    world.refresh_families().unwrap();
    let id = world.id(0).unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.spatial(id).unwrap().local.position, [2901, 0, 0]);
}

#[test]
fn authored_locations_are_relative_to_each_instance_original_home() {
    let mut data = location_task_scripts(1, -1);
    data.instances[0].map_position = [10, 0, 0];
    data.instances[1].actor = "ACTOR".into();
    data.instances[1].map_position = [20, 0, 0];
    let actor = data.actors.get_mut("ACTOR").unwrap();
    actor.instances = 2;
    actor.instance_variables.push(vec![]);
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    for (index, expected) in [3584, 6144].into_iter().enumerate() {
        let id = world.id(index).unwrap();
        stage(&mut world, id, BODY);
        assert_eq!(world.spatial(id).unwrap().local.position, [expected, 0, 0]);
    }
}

#[test]
fn location_movement_quantizes_normalized_components_and_snaps_after_overshoot() {
    let mut data = location_task_scripts(1, 0);
    data.actors.get_mut("ACTOR").unwrap().location_offsets = vec![[3, 4, 0]];
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    world
        .advance(
            id,
            BODY,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock {
                    nominal_ticks: Some(1),
                    frame_scale: Some(384),
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.spatial(id).unwrap().local.position, [4, 5, 0]);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
    stage(&mut world, id, TASKS);
    assert_eq!(world.spatial(id).unwrap().local.position, [3, 4, 0]);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
}
