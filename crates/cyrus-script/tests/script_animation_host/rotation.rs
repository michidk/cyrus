//! Rotation contracts.
use super::*;

#[test]
fn ordinary_rotation_lock_restores_angle_after_script_task_without_cancelling_it() {
    for (axis, attribute, component) in [
        (0, Attribute::StopXRotate, 0),
        (1, Attribute::StopYRotate, 1),
        (2, Attribute::StopZRotate, 2),
    ] {
        let mut data = axis_task_scripts(Native::RotateByAxis, axis, 128, 4);
        data.definition.functions.push(Function {
            name: Native::SetMyAttr,
            kind: CallKind::Function,
            param_count: 2,
        });
        let actor = data.actors.get_mut("ACTOR").unwrap();
        actor.program.steps = std::mem::take(&mut actor.program.steps)
            .into_iter()
            .map(|(offset, mut step)| {
                step.next += 1;
                (offset + 1, step)
            })
            .collect();
        actor.program.steps.insert(
            0,
            Step {
                next: 1,
                operation: Operation::Call {
                    call: Call {
                        function_id: 4,
                        kind: CallKind::Function,
                        target: Object::Me,
                        function: Native::SetMyAttr,
                        arguments: vec![
                            Value::Integer {
                                value: attribute.index() as i32,
                            },
                            Value::Integer { value: 1 },
                        ],
                    },
                },
            },
        );
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        world.snapshot_spatial(id).unwrap();
        stage(&mut world, id, BODY);
        assert_eq!(world.actors()[0].attributes()[attribute], 1);
        assert_eq!(world.spatial(id).unwrap().local.angles[component], 32);
        world.restore_axis_locks(id).unwrap();
        assert_eq!(world.spatial(id).unwrap().local.angles[component], 0);
        assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
        world.refresh_transform(id).unwrap();
        assert_eq!(
            world.spatial(id).unwrap().local.matrix,
            cyrus_world::transform::Matrix::IDENTITY
        );
    }
}

#[test]
fn axis_movement_preserves_quantization_and_elapsed_position_contracts() {
    for (function, delta, expected) in [
        (Native::MoveByAxis, 2560, [512, 1024, 1536, 2560]),
        (Native::MoveByAxis, -2560, [-768, -1536, -2304, -2560]),
        (Native::SMoveByAxis, 2560, [0, 640, 1280, 2560]),
        (Native::SMoveByAxis, -2560, [0, -640, -1280, -2560]),
        (Native::MoveByAxis, 100, [0, 0, 0, 100]),
        (Native::MoveByAxis, -100, [-100, -100, -100, -100]),
    ] {
        let data = axis_task_scripts(function, 1, delta, 4);
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        for (index, position) in expected.into_iter().enumerate() {
            stage(&mut world, id, if index == 0 { BODY } else { TASKS });
            assert_eq!(
                world.spatial(id).unwrap().local.position,
                [0, position, 0],
                "{function} {delta} invocation {index}"
            );
        }
        assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
        stage(&mut world, id, BODY);
        assert_eq!(world.flags(), [9]);
    }
}

#[test]
fn movement_zero_target_is_reinitialized_even_after_initial_completion() {
    let mut data = axis_task_scripts(Native::MoveByAxis, 0, -256, 1);
    data.instances[0].map_position[0] = 1;
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.spatial(id).unwrap().local.position, [0; 3]);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
    stage(&mut world, id, TASKS);
    assert_eq!(world.spatial(id).unwrap().local.position, [-256, 0, 0]);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
}

#[test]
fn axis_movement_keeps_distinct_invalid_axis_and_zero_duration_rules() {
    for (function, axis, duration, expected) in [
        (Native::MoveByAxis, -1, 4, [0, 0, 512]),
        (Native::SMoveByAxis, -1, 4, [0, 0, 0]),
        (Native::MoveByAxis, 0, 0, [0, 0, 0]),
    ] {
        let data = axis_task_scripts(function, axis, 2560, duration);
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        stage(&mut world, id, BODY);
        assert_eq!(world.spatial(id).unwrap().local.position, expected);
    }
    let data = axis_task_scripts(Native::SMoveByAxis, 0, 2560, 0);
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
    assert!(format!("{error:#}").contains("sMoveByAxis division by zero"));
    assert_eq!(world.spatial(id).unwrap().local.position, [0; 3]);
}

#[test]
fn absolute_rotation_matches_original_angle_sequences_and_completion() {
    let cases: &[(Native, u32, i32, i32, &[i32])] = &[
        (Native::RotateToAxis, 0, 512, 4, &[128, 256, 384, 512]),
        (Native::RotateToAxis, 0, 1536, 4, &[1920, 1792, 1664, 1536]),
        (Native::RotateToAxis, 2040, 8, 4, &[2044, 0, 4, 8]),
        (Native::RotateToAxis, 512, 512, 4, &[512]),
        (Native::RotateToAxis, 0, 512, 0, &[0]),
        (Native::SRotateToAxis, 0, 512, 4, &[0, 170, 341, 512]),
        (Native::SRotateToAxis, 0, 1536, 4, &[0, 1877, 1706, 1536]),
        (Native::SRotateToAxis, 0, 1500, 4, &[0, 1889, 1730, 1500]),
        (Native::SRotateToAxis, 2040, 8, 4, &[2040, 2045, 2, 8]),
        (Native::SRotateByAxis, 0, 512, 4, &[0, 128, 256, 512]),
        (Native::SRotateByAxis, 0, -512, 4, &[0, 1920, 1792, 1536]),
        (Native::SRotateByAxis, 2040, 16, 4, &[2040, 2044, 0, 8]),
        (Native::SRotateByAxis, 0, -1, 4, &[0, 0, 0, 2047]),
        (Native::SRotateByAxis, 1026, 512, 1, &[1538]),
    ];
    for &(function, initial, target, duration, expected) in cases {
        let mut data = axis_task_scripts(function, 1, target, duration);
        data.instances[0].angles[1] = initial;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        for (index, &angle) in expected.iter().enumerate() {
            stage(&mut world, id, if index == 0 { BODY } else { TASKS });
            assert_eq!(
                world.spatial(id).unwrap().local.angles,
                [0, angle, 0],
                "{function}, initial {initial}, target {target}, invocation {index}"
            );
            assert_eq!(
                world.actors()[0].runtime().unwrap().active_tasks(),
                usize::from(index == 0 || index + 1 < expected.len())
            );
        }
        if expected.len() == 1 {
            stage(&mut world, id, TASKS);
            assert_eq!(world.spatial(id).unwrap().local.angles[1], expected[0]);
            assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
        }
        stage(&mut world, id, BODY);
        assert_eq!(world.flags(), [9]);
    }
}

#[test]
fn absolute_rotation_nominal_fallback_preserves_direction_and_scaled_duration_fault_is_contextual()
{
    use cyrus_script::script::{ScriptClock, ScriptInputs};
    let data = axis_task_scripts(Native::RotateToAxis, 1, 1536, 4);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    let zero = ScriptInputs {
        clock: ScriptClock {
            nominal_ticks: Some(0),
            frame_scale: Some(0),
            ..Default::default()
        },
        ..Default::default()
    };
    world.advance(id, BODY, zero, None, None, 30).unwrap();
    assert_eq!(world.spatial(id).unwrap().local.angles, [0; 3]);
    world
        .advance(
            id,
            TASKS,
            ScriptInputs {
                clock: ScriptClock {
                    nominal_ticks: Some(1),
                    ..zero.clock
                },
                ..zero
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.spatial(id).unwrap().local.angles, [0, 2047, 0]);
    for (function, duration) in [(Native::SRotateToAxis, 1), (Native::SRotateByAxis, 0)] {
        let data = axis_task_scripts(function, 1, 512, duration);
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        let error = world.advance(id, BODY, zero, None, None, 30).unwrap_err();
        assert!(
            format!("{error:#}").contains(&format!("{function} duration causes division by zero"))
        );
        assert_eq!(world.spatial(id).unwrap().local.angles, [0; 3]);
        assert_eq!(world.flags(), [0]);
    }
}

#[test]
fn rotation_changes_local_angles_and_completes_before_body_continues() {
    let data = axis_task_scripts(Native::RotateByAxis, 1, 128, 4);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.spatial(id).unwrap().local.angles, [0, 32, 0]);
    assert_eq!(world.flags(), [0]);
    for expected in [64, 96, 128] {
        stage(&mut world, id, TASKS);
        assert_eq!(world.spatial(id).unwrap().local.angles, [0, expected, 0]);
    }
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn rotation_zero_scale_and_nominal_tick_fallback_remain_distinct() {
    use cyrus_script::script::{ScriptClock, ScriptInputs};
    let data = axis_task_scripts(Native::RotateByAxis, -1, -128, 4);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    let zero = ScriptInputs {
        clock: ScriptClock {
            frame_scale: Some(0),
            nominal_ticks: Some(0),
            ..Default::default()
        },
        ..Default::default()
    };
    world.advance(id, BODY, zero, None, None, 30).unwrap();
    assert_eq!(world.spatial(id).unwrap().local.angles, [0; 3]);
    let tick = ScriptInputs {
        clock: ScriptClock {
            nominal_ticks: Some(256),
            ..zero.clock
        },
        ..zero
    };
    world.advance(id, TASKS, tick, None, None, 30).unwrap();
    // The fallback sign follows the saved target, not the negative delta.
    assert_eq!(world.spatial(id).unwrap().local.angles, [0, 0, 1]);
    world.advance(id, TASKS, zero, None, None, 30).unwrap();
    assert_eq!(world.spatial(id).unwrap().local.angles, [0, 0, 1]);
}

#[test]
fn spatial_timing_is_checked_before_script_mutation() {
    use cyrus_script::script::ScriptInputs;
    let data = axis_task_scripts(Native::RotateByAxis, 0, 128, 4);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    assert!(
        world
            .advance(id, BODY, ScriptInputs::default(), None, None, 30)
            .is_err()
    );
    assert_eq!(world.spatial(id).unwrap().local.angles, [0; 3]);
    assert!(world.actors()[0].failure().is_none());
    stage(&mut world, id, BODY);
    assert_eq!(world.spatial(id).unwrap().local.angles, [32, 0, 0]);
}

#[test]
fn routed_rotation_keeps_receiver_angles_and_task_slots() {
    let mut data = axis_task_scripts(Native::RotateByAxis, 1, 128, 4);
    let operation = &mut data
        .actors
        .get_mut("ACTOR")
        .unwrap()
        .program
        .steps
        .get_mut(&0)
        .unwrap()
        .operation;
    let Operation::Call { call } = operation else {
        unreachable!()
    };
    call.target = Object::Named { string: 0 };
    *operation = Operation::ObjectCall { call: call.clone() };
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let caller = world.id(0).unwrap();
    let receiver = world.id(1).unwrap();
    stage(&mut world, caller, BODY);
    assert_eq!(world.spatial(caller).unwrap().local.angles, [0; 3]);
    assert_eq!(world.spatial(receiver).unwrap().local.angles, [0, 32, 0]);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(world.actors()[1].runtime().unwrap().active_tasks(), 1);
    stage(&mut world, receiver, TASKS);
    assert_eq!(world.spatial(receiver).unwrap().local.angles, [0, 64, 0]);
}

#[test]
fn attached_facing_stays_composed_until_family_refresh() {
    use cyrus_script::script::{PlayerQuery, QueryInputs};
    use cyrus_soup::Argument;
    let mut data = axis_task_scripts(Native::RotateByAxis, 1, 128, 4);
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::Slave] = 1;
    data.actors.get_mut("OTHER").unwrap().attributes[Attribute::Master] = 1;
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    world.refresh_families().unwrap();
    let id = world.id(0).unwrap();
    world.snapshot_spatial(id).unwrap();
    stage(&mut world, id, BODY);
    let query = QueryInputs {
        player: Some(PlayerQuery {
            position: [0; 3],
            heading: 0,
        }),
        distance_override: None,
        fallback_position: None,
        linked_position: None,
    };
    let args = [Argument::Integer(0), Argument::Integer(0)];
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 32);
    assert_eq!(
        world
            .spatial(id)
            .unwrap()
            .query(Native::PlayerFacing, &args, query)
            .unwrap(),
        Some(1)
    );
    world.refresh_families().unwrap();
    assert_eq!(world.spatial(id).unwrap().effective.unwrap().angles[1], 32);
    assert_eq!(
        world
            .spatial(id)
            .unwrap()
            .query(Native::PlayerFacing, &args, query)
            .unwrap(),
        Some(0)
    );
}

#[test]
fn cancelling_rotation_retains_last_local_angle() {
    let mut data = axis_task_scripts(Native::RotateByAxis, 1, 128, 4);
    let actor = data.actors.get_mut("ACTOR").unwrap();
    let Operation::Call { call } = &mut actor.program.steps.get_mut(&0).unwrap().operation else {
        unreachable!()
    };
    call.kind = CallKind::Multitask;
    actor.program.steps.get_mut(&1).unwrap().operation = Operation::TaskStop { label: 0 };
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 32);
    stage(&mut world, id, TASKS);
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 32);
}

#[test]
fn rotation_reevaluates_delta_without_replacing_saved_target() {
    let mut data = axis_task_scripts(Native::RotateByAxis, 1, 128, 4);
    data.definition.flags[0].initial_value = 128;
    let actor = data.actors.get_mut("ACTOR").unwrap();
    let Operation::Call { call } = &mut actor.program.steps.get_mut(&0).unwrap().operation else {
        unreachable!()
    };
    call.kind = CallKind::Multitask;
    call.arguments[1] = Value::Read {
        place: Place::Flag { index: 0 },
    };
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 32);
    stage(&mut world, id, TASKS);
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 34);
    for _ in 0..41 {
        stage(&mut world, id, TASKS);
    }
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 126);
    stage(&mut world, id, TASKS);
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 128);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
}
