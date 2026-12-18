//! Locomotion contracts.
use super::*;

#[test]
fn move_backward_requests_the_walk_group_then_steps_along_the_reversed_heading() {
    let data = move_backward_scripts(8);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(
            id,
            &move_backward_animations(&data, &[0, 19]),
            AnimationGroup::PANIC,
        )
        .unwrap();
    let hud = locomotion_hud();
    let start = world.spatial(id).unwrap().local.position;
    let mut moved = 0;
    for index in 0..4 {
        locomotion_stage(&mut world, id, if index == 0 { BODY } else { TASKS }, &hud);
        let position = world.spatial(id).unwrap().local.position;
        moved += (0..3)
            .map(|axis| i64::from(position[axis]) - i64::from(start[axis]))
            .map(i64::abs)
            .sum::<i64>()
            - moved;
    }
    // Eight units per step: 2048 Q8 units each time the walk group is current and unsuppressed.
    assert!(moved >= 2048 && moved % 2048 == 0, "moved {moved}");
    assert_eq!(
        world.actors()[0].control_state().unwrap().motion_direction,
        MotionDirection::WALK_BACKWARD
    );
    stage(&mut world, id, BODY);
    assert_eq!(
        world.flags(),
        [9],
        "the task completed after four invocations"
    );
}

#[test]
fn move_backward_without_the_group_never_moves_and_still_completes() {
    let data = move_backward_scripts(8);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(
            id,
            &move_backward_animations(&data, &[0]),
            AnimationGroup::PANIC,
        )
        .unwrap();
    let hud = locomotion_hud();
    let start = world.spatial(id).unwrap().local.position;
    for index in 0..4 {
        locomotion_stage(&mut world, id, if index == 0 { BODY } else { TASKS }, &hud);
    }
    assert_eq!(world.spatial(id).unwrap().local.position, start);
    locomotion_stage(&mut world, id, BODY, &hud);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn strafes_outside_combat_stance_need_the_lateral_step_check_input() {
    for name in [Native::MoveLeft, Native::MoveRight] {
        let (mut world, id) = strafe_world(name, 8);
        let hud = locomotion_hud();
        let error = strafe_stage(&mut world, id, BODY, &hud, None).unwrap_err();
        assert!(
            format!("{error:#}").contains("lateral step check input unavailable"),
            "{name}: {error:#}"
        );
        assert_eq!(
            world.actors()[0].control_state().unwrap().motion_direction,
            if name == Native::MoveLeft {
                MotionDirection::LEFT
            } else {
                MotionDirection::RIGHT
            }
        );
    }
}

#[test]
fn deep_water_strafes_need_the_edge_probe_after_the_lateral_step_check() {
    for name in [Native::MoveLeft, Native::MoveRight] {
        let (mut world, id) = strafe_world(name, 8);
        world.set_actor_surface(id, Surface::DEEPWATER).unwrap();
        let hud = locomotion_hud();
        let error = strafe_stage(&mut world, id, BODY, &hud, Some(true)).unwrap_err();
        assert!(
            format!("{error:#}").contains("edge probe input unavailable"),
            "{name}: {error:#}"
        );
        // A blocked lateral step completes before the probe is consulted.
        let (mut world, id) = strafe_world(name, 8);
        world
            .set_actor_surface(id, Surface::SCAPEDEEPWATER)
            .unwrap();
        strafe_stage(&mut world, id, BODY, &hud, Some(false)).unwrap();
    }
}

#[test]
fn a_blocked_lateral_step_completes_without_moving_or_requesting_a_group() {
    for name in [Native::MoveLeft, Native::MoveRight] {
        let (mut world, id) = strafe_world(name, 8);
        let hud = locomotion_hud();
        let start = world.spatial(id).unwrap().local.position;
        strafe_stage(&mut world, id, BODY, &hud, Some(false)).unwrap();
        for _ in 0..3 {
            strafe_stage(&mut world, id, TASKS, &hud, Some(false)).unwrap();
        }
        assert_eq!(world.spatial(id).unwrap().local.position, start, "{name}");
        assert_eq!(
            world.actors()[0].control_state().unwrap().motion_direction,
            if name == Native::MoveLeft {
                MotionDirection::LEFT
            } else {
                MotionDirection::RIGHT
            }
        );
    }
}

#[test]
fn ordinary_strafes_step_a_quarter_turn_off_the_heading_when_the_check_passes() {
    for name in [Native::MoveLeft, Native::MoveRight] {
        let (mut world, id) = strafe_world(name, 8);
        let hud = locomotion_hud();
        let start = world.spatial(id).unwrap().local.position;
        let mut moved = 0;
        for index in 0..4 {
            strafe_stage(
                &mut world,
                id,
                if index == 0 { BODY } else { TASKS },
                &hud,
                Some(true),
            )
            .unwrap();
            let position = world.spatial(id).unwrap().local.position;
            moved += (0..3)
                .map(|axis| i64::from(position[axis]) - i64::from(start[axis]))
                .map(i64::abs)
                .sum::<i64>()
                - moved;
        }
        // The first steps ramp by the packed counter, so only require movement and the called flag.
        assert!(moved > 0, "{name} moved {moved}");
        let control = world.actors()[0].control_state().unwrap();
        assert_eq!(
            control.motion_direction,
            if name == Native::MoveLeft {
                MotionDirection::LEFT
            } else {
                MotionDirection::RIGHT
            }
        );
    }
}

#[test]
fn move_forward_steps_along_the_heading_when_the_step_check_passes() {
    let (mut world, id, _) = move_forward_world(8);
    let hud = locomotion_hud();
    let start = world.spatial(id).unwrap().local.position;
    for index in 0..4 {
        forward_stage(
            &mut world,
            id,
            if index == 0 { BODY } else { TASKS },
            &hud,
            Some(true),
        )
        .unwrap();
    }
    let position = world.spatial(id).unwrap().local.position;
    let moved: i64 = (0..3)
        .map(|axis| (i64::from(position[axis]) - i64::from(start[axis])).abs())
        .sum();
    assert!(moved >= 2048 && moved % 2048 == 0, "moved {moved}");
    assert_eq!(
        world.actors()[0].control_state().unwrap().motion_direction,
        MotionDirection::FORWARD
    );
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn move_forward_blocked_by_its_step_check_never_moves_and_keeps_the_direction_clear() {
    let (mut world, id, _) = move_forward_world(8);
    let hud = locomotion_hud();
    let start = world.spatial(id).unwrap().local.position;
    for index in 0..4 {
        forward_stage(
            &mut world,
            id,
            if index == 0 { BODY } else { TASKS },
            &hud,
            Some(false),
        )
        .unwrap();
    }
    assert_eq!(world.spatial(id).unwrap().local.position, start);
    assert_eq!(
        world.actors()[0].control_state().unwrap().motion_direction,
        MotionDirection::NONE
    );
}

#[test]
fn move_forward_without_a_step_check_input_reports_it() {
    let (mut world, id, _) = move_forward_world(8);
    let hud = locomotion_hud();
    let error = forward_stage(&mut world, id, BODY, &hud, None).unwrap_err();
    assert!(format!("{error:#}").contains("forward step check input unavailable"));
}

#[test]
fn backward_attribute_ramp_survives_task_passes_and_world_restoration() {
    use cyrus_script::script::{GameplayGlobals, WorldRestoreContext, WorldSnapshotSources};
    let mut data = move_backward_scripts(8);
    data.updates.animation_system = false;
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::StepType] = 1;
    data.content_id = data.content_identity().unwrap();
    let animation = counter_animations(&data);
    let collision = cyrus_assets::collision::CollisionScene::default();
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: None,
        player: None,
        scripts: &data,
        animations: &animation,
        collision: &collision,
    };
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let mut id = world.id(0).unwrap();
    world
        .bind_animation(id, &animation, AnimationGroup::PANIC)
        .unwrap();
    let hud = locomotion_hud();
    for (index, (z, counter)) in [(-512, 64), (-1194, 128), (-2218, 192), (-4266, 192)]
        .into_iter()
        .enumerate()
    {
        locomotion_stage(&mut world, id, if index == 0 { BODY } else { TASKS }, &hud);
        assert_eq!(world.spatial(id).unwrap().local.position, [0, 0, z]);
        assert_eq!(
            world.actors()[0].control_state().unwrap().move_counter,
            counter
        );
        if index == 0 {
            let saved = serde_json::to_vec(&world.snapshot(&sources).unwrap()).unwrap();
            world = ScriptWorld::from_snapshot(
                serde_json::from_slice(&saved).unwrap(),
                &sources,
                WorldRestoreContext {
                    generation: 2,
                    globals: GameplayGlobals::default(),
                    samples: &BTreeMap::new(),
                },
            )
            .unwrap();
            id = world.id(0).unwrap();
        }
    }
}

#[test]
fn routed_backward_task_advances_only_the_receivers_counter() {
    let mut data = move_backward_scripts(8);
    data.updates.animation_system = false;
    let step = data
        .actors
        .get_mut("ACTOR")
        .unwrap()
        .program
        .steps
        .get_mut(&0)
        .unwrap();
    let Operation::Call { mut call } = step.operation.clone() else {
        unreachable!()
    };
    call.target = Object::Named { string: 0 };
    step.operation = Operation::ObjectCall { call };
    let receiver = data.actors.get_mut("OTHER").unwrap();
    receiver.attributes[Attribute::BackwardSpeed] = 8;
    receiver.attributes[Attribute::StepType] = 3;
    data.content_id = data.content_identity().unwrap();
    let animation = counter_animations(&data);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let caller = world.id(0).unwrap();
    let receiver = world.id(1).unwrap();
    world
        .bind_animation(receiver, &animation, AnimationGroup::PANIC)
        .unwrap();
    let hud = locomotion_hud();
    locomotion_stage(&mut world, caller, BODY, &hud);
    assert_eq!(world.actors()[0].control_state().unwrap().move_counter, 0);
    assert_eq!(world.actors()[1].control_state().unwrap().move_counter, 64);
    for z in [0, -1024, -3072] {
        locomotion_stage(&mut world, receiver, TASKS, &hud);
        assert_eq!(world.spatial(receiver).unwrap().local.position, [0, 0, z]);
    }
    assert_eq!(world.spatial(caller).unwrap().local.position, [0; 3]);
}

#[test]
fn forward_task_stops_reading_the_step_check_after_three_steps() {
    let (mut world, id, _) = move_forward_world(8);
    let hud = locomotion_hud();
    for index in 0..3 {
        forward_stage(
            &mut world,
            id,
            if index == 0 { BODY } else { TASKS },
            &hud,
            Some(true),
        )
        .unwrap();
    }
    assert_eq!(world.actors()[0].control_state().unwrap().move_counter, 48);
    let before = world.spatial(id).unwrap().local.position;
    forward_stage(&mut world, id, TASKS, &hud, None).unwrap();
    assert_eq!(
        world.spatial(id).unwrap().local.position,
        [before[0], before[1], before[2] + 2048]
    );
}

#[test]
fn directional_motion_and_forward_tasks_share_the_same_packed_counter() {
    let (mut world, id, _) = move_forward_world(8);
    world.set_actor_surface(id, Surface::UNKNOWN).unwrap();
    assert_eq!(
        world.apply_ordinary_directional_motion(id, 2, 0).unwrap(),
        Some(MotionDirection::FORWARD)
    );
    assert_eq!(world.actors()[0].control_state().unwrap().move_counter, 48);
    assert_eq!(
        serde_json::to_value(world.globals()).unwrap()["locomotion_called"],
        4
    );
    forward_stage(&mut world, id, BODY, &locomotion_hud(), None).unwrap();
    assert_eq!(world.spatial(id).unwrap().local.position, [0, 0, 2048]);
}

#[test]
fn ordinary_wrapper_clears_unused_counters_and_previous_called_flags() {
    use cyrus_script::script::{OrdinaryInputs, ScriptInputs};
    let mut data = scripts(vec![Operation::End { target: 0 }]);
    for placement in &mut data.instances {
        placement.object_type = PlacementType::MODEL;
        placement.active = 1;
    }
    data.content_id = data.content_identity().unwrap();
    let animation = animations(&data, false);
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    for index in 0..2 {
        let id = world.id(index).unwrap();
        world
            .bind_animation(id, &animation, AnimationGroup::IDLE1)
            .unwrap();
        world.set_actor_surface(id, Surface::UNKNOWN).unwrap();
        world.apply_ordinary_directional_motion(id, 3, 0).unwrap();
        assert_eq!(
            world.actors()[index].control_state().unwrap().move_counter,
            192
        );
    }
    world
        .update_ordinary(
            &animation,
            [0; 2],
            OrdinaryInputs {
                scripts: ScriptInputs {
                    nominal_ticks: Some(1),
                    frame_scale: Some(256),
                    hud: Some(&locomotion_hud()),
                    shell_execution: Some(false),
                    ..Default::default()
                },
                scene: None,
            },
            &mut cyrus_game::random::EngineRandom::default(),
            &mut |_, _| Ok(()),
            100,
        )
        .unwrap();
    for actor in world.actors() {
        assert!(actor.failure().is_none(), "{:?}", actor.failure());
        assert_eq!(actor.control_state().unwrap().move_counter, 0);
    }
}

#[test]
fn walk_forward_without_collision_attribute_bits_passes_its_step_checks() {
    let (mut world, id) = walk_forward_world_with(0, false, 0);
    forward_stage(&mut world, id, BODY, &locomotion_hud(), None).unwrap();
    assert_eq!(
        world.actors()[0].control_state().unwrap().motion_direction,
        MotionDirection::WALK_FORWARD
    );
}

#[test]
fn walk_forward_requires_live_geometry_instead_of_a_sampled_forward_result() {
    let (mut world, id) = walk_forward_world(0, false);
    let error = forward_stage(&mut world, id, BODY, &locomotion_hud(), Some(true)).unwrap_err();
    assert!(
        format!("{error:#}").contains("WalkForward forward step check input unavailable"),
        "{error:#}"
    );
    assert_eq!(
        world.actors()[0].control_state().unwrap().motion_direction,
        MotionDirection::NONE
    );
    assert_eq!(world.spatial(id).unwrap().local.position, [0; 3]);
}

#[test]
fn walk_forward_delegates_to_move_forward_before_its_own_step_check_in_deep_water() {
    let (mut world, id) = walk_forward_world(2, false);
    forward_stage(&mut world, id, BODY, &locomotion_hud(), Some(false)).unwrap();
    assert_eq!(
        world.actors()[0].control_state().unwrap().motion_direction,
        MotionDirection::NONE
    );
    assert_eq!(world.spatial(id).unwrap().local.position, [0; 3]);
}

#[test]
fn walk_forward_lifecycle_bypass_moves_without_unused_geometry_on_call_and_poll() {
    let (mut world, id) = walk_forward_world(0, true);
    let hud = locomotion_hud();
    for (index, z) in [512, 1194, 2218, 4266].into_iter().enumerate() {
        forward_stage(
            &mut world,
            id,
            if index == 0 { BODY } else { TASKS },
            &hud,
            None,
        )
        .unwrap();
        assert_eq!(world.spatial(id).unwrap().local.position, [0, 0, z]);
        let control = world.actors()[id.index].control_state().unwrap();
        assert_eq!(control.motion_direction, MotionDirection::WALK_FORWARD);
        assert_eq!(control.move_counter, ((index + 1).min(3) as u8) << 4);
        assert_eq!(control.last_collide.bits() & 0xff, 0);
    }
    assert_eq!(
        world.actors()[id.index].runtime().unwrap().active_tasks(),
        0
    );
}
