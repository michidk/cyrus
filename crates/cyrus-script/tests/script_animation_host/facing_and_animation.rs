//! Facing and animation contracts.
use super::*;

#[test]
fn face_player_turns_toward_the_selected_player_over_its_duration() {
    use cyrus_script::script::{PlayerQuery, QueryInputs};
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Task,
                target: Object::Me,
                function: Native::FacePlayer,
                arguments: vec![Value::Integer { value: 4 }],
            },
        },
        flag(),
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::FacePlayer,
        param_count: 1,
        kind: CallKind::Task,
    });
    data.instances[0].angles[1] = 1024;
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    let origin = world.spatial(id).unwrap().local.position;
    let inputs = || cyrus_script::script::ScriptInputs {
        clock: cyrus_script::script::ScriptClock::nominal(1),
        player: cyrus_script::script::PlayerInputs {
            player_query: Some(QueryInputs {
                player: Some(PlayerQuery {
                    position: [origin[0], origin[1], origin[2] + 512],
                    heading: 0,
                }),
                linked_position: None,
                distance_override: None,
                fallback_position: None,
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    // Bearing zero: the heading closes a 1024-unit gap in four equal steps and wraps to zero.
    for (index, angle) in [1280, 1536, 1792, 0].into_iter().enumerate() {
        let stage = if index == 0 { BODY } else { TASKS };
        world.advance(id, stage, inputs(), None, None, 30).unwrap();
        assert_eq!(world.spatial(id).unwrap().local.angles[1], angle, "{index}");
        assert_eq!(
            world.actors()[0].runtime().unwrap().active_tasks(),
            usize::from(index < 3)
        );
    }
    assert_eq!(world.spatial(id).unwrap().local.position, origin);
}

#[test]
fn face_location_turns_toward_the_start_by_the_tick_distance_to_its_deadline() {
    // The receiver sits 512 units before its start, so the start bears zero: the heading closes a
    // 1024-unit gap with the divisor `|tick - deadline|` shrinking 4, 3, 2, 1 and, unlike
    // FacePlayer, is stored without wrapping back to zero.
    let (mut world, id) = face_location_world(1024, [0, 0, -512], 0, 4);
    for (tick, angle) in [(0, 1280), (1, 1536), (2, 1792), (3, 2048)] {
        let inputs = cyrus_script::script::ScriptInputs {
            clock: cyrus_script::script::ScriptClock {
                nominal_ticks: Some(1),
                frame_scale: Some(256),
                combat_clock_sample: Some(tick),
                ..Default::default()
            },
            ..Default::default()
        };
        let stage = if tick == 0 { BODY } else { TASKS };
        world.advance(id, stage, inputs, None, None, 30).unwrap();
        assert_eq!(
            world.spatial(id).unwrap().local.angles[1],
            angle,
            "tick {tick}"
        );
        assert_eq!(
            world.actors()[0].runtime().unwrap().active_tasks(),
            usize::from(tick < 3),
            "the task completes once the deadline minus one is not above the tick"
        );
    }
}

#[test]
fn face_location_completes_without_a_turn_when_already_facing_and_rejects_unsupported_inputs() {
    let inputs = |tick| cyrus_script::script::ScriptInputs {
        clock: cyrus_script::script::ScriptClock {
            nominal_ticks: Some(1),
            frame_scale: Some(256),
            combat_clock_sample: tick,
            ..Default::default()
        },
        ..Default::default()
    };
    // Facing the start already: a zero gap returns zero at once and leaves the heading.
    let (mut world, id) = face_location_world(0, [0, 0, -512], 0, 4);
    world
        .advance(id, BODY, inputs(Some(0)), None, None, 30)
        .unwrap();
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 0);
    world
        .advance(id, TASKS, inputs(Some(1)), None, None, 30)
        .unwrap();
    assert_eq!(world.spatial(id).unwrap().local.angles[1], 0);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    // Exactly one selector, the location count, reads past the table: an explicit error.
    let failing: Vec<i32> = (0..16)
        .filter(|&selector| {
            let (mut world, id) = face_location_world(1024, [0, 0, -512], selector, 4);
            world
                .advance(id, BODY, inputs(Some(0)), None, None, 30)
                .is_err()
        })
        .collect();
    assert_eq!(failing.len(), 1, "{failing:?}");
    // Without the shared tick counter the task cannot compare its deadline.
    let (mut world, id) = face_location_world(1024, [0, 0, -512], 0, 4);
    let error = world
        .advance(id, BODY, inputs(None), None, None, 30)
        .unwrap_err();
    assert!(format!("{error:#}").contains("shared tick counter unavailable"));
}

#[test]
fn face_angle_and_face_pos_turn_one_step_per_invocation_and_complete_on_arrival() {
    let hud = cyrus_script::script::ScriptHud::default();
    // (function, literal arguments, start heading, turn rate, headings after each invocation)
    let far_ahead = 1_000_000;
    let down: Vec<i32> = (0..62).map(|step| 984 - 16 * step).collect();
    for (function, arguments, start, rate, expected) in [
        // Rate 16 closes the 32 units to 432 in two steps, snapping on the second.
        (Native::FaceAngle, vec![432], 400, 16u8, vec![416, 432]),
        // A point far along +Z has bearing zero; the shortest way from 1000 is down.
        (
            Native::FacePos,
            vec![0, far_ahead],
            1000,
            16,
            down.iter().copied().chain([0]).collect(),
        ),
        // A zero turn rate completes the task, on its next pass like any task, without turning.
        (Native::FaceAngle, vec![432], 400, 0, vec![400, 400]),
    ] {
        let mut data = scripts(vec![
            Operation::Call {
                call: Call {
                    function_id: 3,
                    kind: CallKind::Task,
                    target: Object::Me,
                    function,
                    arguments: arguments
                        .iter()
                        .map(|&value| Value::Integer { value })
                        .collect(),
                },
            },
            flag(),
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: function,
            param_count: arguments.len() as u8,
            kind: CallKind::Task,
        });
        data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::TurnSpeed] = rate;
        data.instances[0].angles[1] = start as u32;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        let origin = world.spatial(id).unwrap().local.position;
        let inputs = || cyrus_script::script::ScriptInputs {
            clock: cyrus_script::script::ScriptClock::nominal(1),
            hud: Some(&hud),
            shell_execution: Some(false),
            ..Default::default()
        };
        let mut sounds =
            |_: cyrus_script::script::ScriptActorId, _: cyrus_script::script::ScriptSound| Ok(());
        let mut headings = Vec::new();
        for index in 0..expected.len() {
            let stage = if index == 0 { BODY } else { TASKS };
            world
                .advance(id, stage, inputs(), Some(&mut sounds), None, 30)
                .unwrap();
            headings.push(world.spatial(id).unwrap().local.angles[1]);
            assert_eq!(
                world.actors()[0].runtime().unwrap().active_tasks(),
                usize::from(index + 1 < expected.len()),
                "{function} rate {rate} invocation {index}"
            );
        }
        assert_eq!(headings, expected, "{function} rate {rate}");
        assert_eq!(world.spatial(id).unwrap().local.position, origin);
    }
}

#[test]
fn turn_to_angle_takes_one_ordinary_step_and_returns_the_signed_difference() {
    let hud = cyrus_script::script::ScriptHud::default();
    // (start yaw, argument, turn rate, yaw after, returned value)
    for (start, target, rate, after, returned) in [
        // Exact equality returns zero and leaves the yaw.
        (400, 400, 16u8, 400, 0),
        // A gap larger than the step turns one step and returns the target minus the yaw.
        (400, 432, 16, 416, 32),
        (432, 400, 16, 416, -32),
        // Within the step it snaps onto the target and returns zero.
        (416, 432, 16, 432, 0),
        // The argument is compared whole, so a full turn more is not equal; the helper masks it.
        (1000, 3048, 16, 1000, 0),
        // A zero turn rate still turns: the step is clamped to eight.
        (400, 432, 0, 408, 32),
    ] {
        let mut data = scripts(vec![
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(Call {
                            function_id: 3,
                            kind: CallKind::Function,
                            target: Object::Me,
                            function: Native::TurnToAngle,
                            arguments: vec![Value::Integer { value: target }],
                        }),
                    },
                    rest: vec![],
                },
            },
            Operation::Yield,
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: Native::TurnToAngle,
            param_count: 1,
            kind: CallKind::Function,
        });
        data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::TurnSpeed] = rate;
        data.instances[0].angles[1] = start as u32;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        let inputs = cyrus_script::script::ScriptInputs {
            clock: cyrus_script::script::ScriptClock::nominal(1),
            hud: Some(&hud),
            shell_execution: Some(false),
            ..Default::default()
        };
        let mut sounds =
            |_: cyrus_script::script::ScriptActorId, _: cyrus_script::script::ScriptSound| Ok(());
        world
            .advance(id, BODY, inputs, Some(&mut sounds), None, 30)
            .unwrap();
        assert_eq!(
            world.spatial(id).unwrap().local.angles[1],
            after,
            "start {start} target {target} rate {rate}"
        );
        assert_eq!(
            world.flags()[0],
            returned,
            "start {start} target {target} rate {rate}"
        );
    }
}

#[test]
fn turn_to_pos_snaps_within_the_threshold_or_turns_one_step_toward_the_point() {
    let hud = cyrus_script::script::ScriptHud::default();
    // (offset from the receiver in Q8, start yaw, yaw after, returned value, snapped)
    for (offset, start, after, returned, snapped) in [
        // Within the threshold ((0 + 1) << 8 at scale 256): exact X and Z, no turn, zero.
        ([100, 0, -50], 400, 400, 0, true),
        // Far along +Z the bearing is zero; from 1000 the first step is down by the rate.
        ([0, 0, 1_000_000], 1000, 984, -1000, false),
    ] {
        let mut data = scripts(vec![
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(Call {
                            function_id: 3,
                            kind: CallKind::Function,
                            target: Object::Me,
                            function: Native::TurnToPos,
                            arguments: vec![
                                Value::Integer { value: 0 },
                                Value::Integer { value: 0 },
                            ],
                        }),
                    },
                    rest: vec![],
                },
            },
            Operation::Yield,
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: Native::TurnToPos,
            param_count: 2,
            kind: CallKind::Function,
        });
        data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::TurnSpeed] = 16;
        data.instances[0].angles[1] = start as u32;
        data.content_id = data.content_identity().unwrap();
        // The point is the receiver's own position plus the offset, so the script's literal
        // arguments are rewritten once the position is known.
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        let origin = world.spatial(id).unwrap().local.position;
        let point = [origin[0] + offset[0], origin[2] + offset[2]];
        let Operation::Assign { formula, .. } = &mut data
            .actors
            .get_mut("ACTOR")
            .unwrap()
            .program
            .steps
            .get_mut(&0)
            .unwrap()
            .operation
        else {
            unreachable!()
        };
        let Value::Call { call } = &mut formula.first else {
            unreachable!()
        };
        call.arguments = point.map(|value| Value::Integer { value }).to_vec();
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        world.prepare_spatial().unwrap();
        let id = world.id(0).unwrap();
        let inputs = cyrus_script::script::ScriptInputs {
            clock: cyrus_script::script::ScriptClock::nominal(1),
            hud: Some(&hud),
            shell_execution: Some(false),
            ..Default::default()
        };
        let mut sounds =
            |_: cyrus_script::script::ScriptActorId, _: cyrus_script::script::ScriptSound| Ok(());
        world
            .advance(id, BODY, inputs, Some(&mut sounds), None, 30)
            .unwrap();
        let local = world.spatial(id).unwrap().local;
        assert_eq!(local.angles[1], after, "offset {offset:?}");
        assert_eq!(world.flags()[0], returned, "offset {offset:?}");
        if snapped {
            assert_eq!([local.position[0], local.position[2]], point);
            assert_eq!(local.position[1], origin[1], "Y is unchanged");
        } else {
            assert_eq!(local.position, origin, "a turn does not move the receiver");
        }
    }
}

#[test]
fn play_animation_requests_the_group_immediately_and_never_blocks_the_script() {
    let data = play_animation_scripts([1, 0]);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&data, false), AnimationGroup::IDLE_LEDGE)
        .unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(
        world.animation_frame(id).unwrap(),
        Some(0),
        "`anim_idle1` started"
    );
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(world.flags(), [9], "the script continued in the same stage");
    // A receiver without prepared animation ignores the request and also continues.
    let data = play_animation_scripts([1, 0]);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    let id = world.id(0).unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
    // Negative groups are not represented.
    let data = play_animation_scripts([-1, 0]);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    let id = world.id(0).unwrap();
    // Signed sixteen-bit operands are admitted. Without an animation host the
    // native is explicitly a no-op and the script continues.
    world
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
        .unwrap();
    assert_eq!(world.flags(), [9]);
}

#[test]
fn installed_play_animation_multitask_retains_one_slot_across_end_and_stops_explicitly() {
    for stop in [false, true] {
        let mut data = play_animation_scripts([10, 0]);
        let actor = data.actors.get_mut("ACTOR").unwrap();
        let Operation::Call { call } = &mut actor.program.steps.get_mut(&0).unwrap().operation
        else {
            unreachable!()
        };
        call.kind = CallKind::Multitask;
        if stop {
            actor.program.steps.get_mut(&1).unwrap().operation = Operation::TaskStop { label: 0 };
        }
        data.content_id = data.content_identity().unwrap();
        let mut animation_data = animations(&data, false);
        for actor in animation_data.metadata["actors"].as_array_mut().unwrap() {
            actor["animation_groups"][1]["group_index"] = json!(10);
        }
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        let id = world.id(0).unwrap();
        world
            .bind_animation(id, &animation_data, AnimationGroup::MISC1)
            .unwrap();
        for _ in 0..8 {
            stage(&mut world, id, BODY);
            stage(&mut world, id, TASKS);
            assert_eq!(
                world.actors()[0].runtime().unwrap().active_tasks(),
                usize::from(!stop)
            );
            assert_eq!(world.animation_frame(id).unwrap(), Some(1));
        }
        if !stop {
            assert_eq!(
                world.flags(),
                [9],
                "the multitask must not block the main thread"
            );
        }
    }
}

#[test]
fn play_animation_task_encodings_reject_unrecovered_operands() {
    for (kind, arguments) in [
        (CallKind::Task, [10, 0]),
        (CallKind::Multitask, [1, 0]),
        (CallKind::Multitask, [10, 1]),
    ] {
        let mut data = play_animation_scripts(arguments);
        let Operation::Call { call } = &mut data
            .actors
            .get_mut("ACTOR")
            .unwrap()
            .program
            .steps
            .get_mut(&0)
            .unwrap()
            .operation
        else {
            unreachable!()
        };
        call.kind = kind;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        let id = world.id(0).unwrap();
        let result = world.advance(
            id,
            BODY,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock::nominal(1),
                ..Default::default()
            },
            None,
            None,
            30,
        );
        assert!(
            result.is_err(),
            "unrecovered {kind:?} {arguments:?} must fail explicitly"
        );
        assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
        assert_eq!(world.flags(), [0]);
    }
}
