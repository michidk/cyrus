//! Playback contracts.
use super::*;

#[test]
fn animation_wait_and_flags_share_one_runtime_and_separate_stages() {
    let scripts = scripts(vec![
        call(1, CallKind::Multitask, Object::Me),
        call(2, CallKind::Task, Object::Me),
        flag(),
        Operation::End { target: 0 },
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, BODY);
    assert_eq!(world.animation_frame(id).unwrap(), Some(1));
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 2);
    assert_eq!(world.flags(), [0]);
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(world.animation_frame(id).unwrap(), Some(0));
}

#[test]
fn routed_animation_owns_receiver_task_and_emits_receiver_identity_synchronously() {
    let scripts = scripts(vec![
        call(1, CallKind::Task, Object::Named { string: 0 }),
        flag(),
        Operation::End { target: 0 },
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 4).unwrap();
    let caller = world.id(0).unwrap();
    let receiver = world.id(1).unwrap();
    world
        .bind_animation(receiver, &animations(&scripts, true), AnimationGroup::IDLE1)
        .unwrap();
    stage(&mut world, receiver, ScriptStage::Animation);
    let mut events = Vec::new();
    world
        .advance(
            caller,
            BODY,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock::nominal(0),
                ..Default::default()
            },
            Some(&mut |id, sound| {
                events.push((id, sound));
                Ok(())
            }),
            None,
            30,
        )
        .unwrap();
    assert_eq!(
        events,
        [(
            receiver,
            ScriptSound::Animation {
                position: None,
                sound: AnimationSound::Play {
                    effect: -17,
                    rate_offset_hz: -64
                },
                surface: Some(Surface::UNKNOWN),
            }
        )]
    );
    assert_eq!(world.animation_frame(receiver).unwrap(), Some(1));
    assert_eq!(world.animation_frame(caller).unwrap(), None);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(world.actors()[1].runtime().unwrap().active_tasks(), 1);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn pause_resume_and_stop_keep_wait_and_animation_tokens_distinct() {
    let scripts = scripts(vec![
        call(1, CallKind::Multitask, Object::Me),
        call(2, CallKind::Multitask, Object::Me),
        Operation::TaskPause { label: 0 },
        Operation::TaskPause { label: 1 },
        Operation::Yield,
        Operation::TaskResume { label: 1 },
        Operation::TaskStop { label: 0 },
        Operation::Yield,
        flag(),
        Operation::End { target: 0 },
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
    stage(&mut world, id, BODY);
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 2);
    stage(&mut world, id, BODY);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
    assert_eq!(world.animation_frame(id).unwrap(), Some(1));
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn missing_ticks_and_stale_or_mismatched_identity_fail_before_mutation() {
    let scripts = scripts(vec![
        call(1, CallKind::Task, Object::Me),
        flag(),
        Operation::End { target: 0 },
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 2).unwrap();
    let id = world.id(0).unwrap();
    let mut asset = animations(&scripts, false);
    asset.world += 1;
    assert!(
        world
            .bind_animation(id, &asset, AnimationGroup::IDLE1)
            .unwrap_err()
            .to_string()
            .contains("belongs to world")
    );
    asset.world = scripts.world;
    asset.metadata["script_content_id"] = "wrong".into();
    assert!(
        world
            .bind_animation(id, &asset, AnimationGroup::IDLE1)
            .unwrap_err()
            .to_string()
            .contains("generation mismatch")
    );
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
    for stage in [BODY, TASKS, ScriptStage::Animation] {
        assert!(
            world
                .advance(
                    id,
                    stage,
                    cyrus_script::script::ScriptInputs {
                        clock: cyrus_script::script::ScriptClock {
                            nominal_ticks: None,
                            frame_scale: Some(256),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    None,
                    None,
                    30
                )
                .unwrap_err()
                .to_string()
                .contains("nominal_ticks")
        );
        assert!(
            world
                .advance(
                    ScriptActorId {
                        generation: 1,
                        ..id
                    },
                    stage,
                    cyrus_script::script::ScriptInputs {
                        clock: cyrus_script::script::ScriptClock::nominal(1),
                        ..Default::default()
                    },
                    None,
                    None,
                    30
                )
                .unwrap_err()
                .to_string()
                .contains("stale")
        );
    }
    let unbound = world.id(1).unwrap();
    assert!(
        world
            .advance(
                unbound,
                BODY,
                cyrus_script::script::ScriptInputs {
                    clock: cyrus_script::script::ScriptClock {
                        nominal_ticks: None,
                        frame_scale: Some(256),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                None,
                None,
                30
            )
            .unwrap_err()
            .to_string()
            .contains("nominal_ticks")
    );
    assert!(world.actors()[1].failure().is_none());
    assert_eq!(world.flags(), [0]);
    assert_eq!(world.animation_frame(id).unwrap(), None);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(
        world.actors()[0]
            .runtime()
            .unwrap()
            .program_counter(Thread::Main),
        Some(0)
    );
    stage(&mut world, id, BODY);
    assert_eq!(world.animation_frame(id).unwrap(), Some(1));
}

#[test]
fn animation_stage_sound_failure_stops_later_effects_and_is_visible() {
    let scripts = scripts(vec![flag(), Operation::End { target: 0 }]);
    let mut data = animations(&scripts, true);
    data.metadata["actors"][0]["animation_groups"][0]["commands"] = json!([
        {"opcode":4,"sound_param":-17,"volume_shift":-1},
        {"opcode":0,"frame_reference":0},{"opcode":2,"value":0}
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &data, AnimationGroup::IDLE1)
        .unwrap();
    let mut calls = 0;
    let mut emit = |_, _| -> anyhow::Result<()> {
        calls += 1;
        anyhow::bail!("sound unavailable")
    };
    let error = world
        .advance(
            id,
            ScriptStage::Animation,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock::nominal(1),
                ..Default::default()
            },
            Some(&mut emit),
            None,
            30,
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("world 17 instance 0 animation stage"));
    assert!(error.contains("sound unavailable"));
    assert_eq!(
        world
            .advance(
                id,
                BODY,
                cyrus_script::script::ScriptInputs {
                    clock: cyrus_script::script::ScriptClock::nominal(1),
                    ..Default::default()
                },
                Some(&mut emit),
                None,
                30
            )
            .unwrap_err()
            .to_string(),
        error
    );
    assert_eq!(
        world
            .advance(
                id,
                ScriptStage::Animation,
                cyrus_script::script::ScriptInputs {
                    clock: cyrus_script::script::ScriptClock::nominal(1),
                    ..Default::default()
                },
                Some(&mut emit),
                None,
                30
            )
            .unwrap_err()
            .to_string(),
        error
    );
    assert_eq!(calls, 1);
    assert_eq!(world.flags(), [0]);
    assert_eq!(world.actors()[0].failure(), Some(error.as_str()));
}

#[test]
fn changing_count_after_animation_task_started_does_not_reset_finite_playback() {
    let mut start = call(1, CallKind::Multitask, Object::Me);
    let Operation::Call { call } = &mut start else {
        unreachable!()
    };
    call.arguments[1] = Value::Read {
        place: Place::Local { index: 0 },
    };
    let mut scripts = scripts(vec![
        start,
        Operation::Yield,
        Operation::Assign {
            destination: Place::Local { index: 0 },
            formula: Formula {
                first: Value::Integer { value: 100 },
                rest: vec![],
            },
        },
        Operation::Yield,
        Operation::End { target: 0 },
    ]);
    let actor = scripts.actors.get_mut("ACTOR").unwrap();
    actor.program.variables = vec![1];
    actor.instance_variables = vec![vec![1]];
    scripts.content_id = scripts.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
    stage(&mut world, id, BODY);
    stage(&mut world, id, TASKS);
    stage(&mut world, id, BODY);
    assert_eq!(world.actors()[0].runtime().unwrap().variables(), [100]);
    stage(&mut world, id, TASKS);
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    assert_eq!(world.animation_frame(id).unwrap(), Some(0));
}

#[test]
fn unsupported_animation_group_is_not_narrowed_into_a_valid_request() {
    let mut start = call(1, CallKind::Task, Object::Me);
    let Operation::Call { call } = &mut start else {
        unreachable!()
    };
    call.arguments[0] = Value::Integer { value: 65_543 };
    let scripts = scripts(vec![start, Operation::End { target: 0 }]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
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
        .unwrap_err()
        .to_string();
    assert!(error.contains("PushAnimation group outside supported signed range"));
    assert_eq!(world.animation_frame(id).unwrap(), None);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
}

#[test]
fn simultaneous_animation_tasks_share_playback_but_complete_independently() {
    let scripts = scripts(vec![
        call(1, CallKind::Multitask, Object::Me),
        call(1, CallKind::Multitask, Object::Me),
        Operation::Yield,
        flag(),
        Operation::End { target: 0 },
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
    stage(&mut world, id, BODY);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 2);
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 2);
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, ScriptStage::Animation);
    stage(&mut world, id, TASKS);
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 0);
    stage(&mut world, id, BODY);
    assert_eq!(world.flags(), [9]);
}

#[test]
fn routed_animation_failure_is_reported_on_both_receiver_and_caller() {
    let scripts = scripts(vec![
        call(1, CallKind::Task, Object::Named { string: 0 }),
        flag(),
        Operation::End { target: 0 },
    ]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let caller = world.id(0).unwrap();
    let receiver = world.id(1).unwrap();
    world
        .bind_animation(receiver, &animations(&scripts, true), AnimationGroup::IDLE1)
        .unwrap();
    let mut calls = 0;
    let mut fail = |_: ScriptActorId, _: ScriptSound| {
        calls += 1;
        anyhow::bail!("sound sink failed")
    };
    assert!(
        world
            .advance(
                caller,
                BODY,
                cyrus_script::script::ScriptInputs {
                    clock: cyrus_script::script::ScriptClock::nominal(0),
                    ..Default::default()
                },
                Some(&mut fail),
                None,
                30
            )
            .is_err()
    );
    for id in [caller, receiver] {
        assert!(
            world.actors()[id.index]
                .failure()
                .unwrap()
                .contains("sound sink failed")
        );
        assert!(
            world
                .advance(
                    id,
                    ScriptStage::Animation,
                    cyrus_script::script::ScriptInputs {
                        clock: cyrus_script::script::ScriptClock::nominal(0),
                        ..Default::default()
                    },
                    Some(&mut fail),
                    None,
                    30
                )
                .is_err()
        );
    }
    assert_eq!(calls, 1);
    assert_eq!(world.flags(), [0]);
}

#[test]
fn missing_animation_group_keeps_requesting_fallback_without_completing_task() {
    let mut request = call(1, CallKind::Task, Object::Me);
    let Operation::Call { call } = &mut request else {
        unreachable!()
    };
    call.arguments[0] = Value::Integer { value: 8 };
    let scripts = scripts(vec![request, flag(), Operation::End { target: 0 }]);
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(id, &animations(&scripts, false), AnimationGroup::IDLE1)
        .unwrap();
    stage(&mut world, id, BODY);
    for _ in 0..3 {
        stage(&mut world, id, ScriptStage::Animation);
        stage(&mut world, id, TASKS);
        stage(&mut world, id, BODY);
        assert_eq!(world.animation_frame(id).unwrap(), Some(0));
        assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
        assert_eq!(world.flags(), [0]);
    }
}
