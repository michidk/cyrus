//! Restore contracts.
use super::*;

#[test]
fn animation_restore_keeps_started_state_without_repeating_requests_or_cues() {
    use crate::script::tasks::AnimationCall;
    use cyrus_assets::animation::Animations;
    let data = Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{
        "script_name":"ACTOR", "animation_groups":[
            {"group_index":0,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":10},{"opcode":2,"value":0}]},
            {"group_index":7,"anim_id":1,"anim_type":1,"commands":[{"opcode":4,"sound_param":4,"volume_shift":0},{"opcode":0,"frame_reference":70},{"opcode":0,"frame_reference":71},{"opcode":1}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let mut animation = ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap();
    let mut frame = None;
    let mut sounds = vec![];
    let mut tasks = NativeTasks::default();
    let args = [Argument::Integer(7), Argument::Integer(2)];
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    {
        let mut emit = |sound| {
            sounds.push(sound);
            Ok(())
        };
        let mut input = Some(AnimationCall {
            animation: &mut animation,
            ticks: 1,
            frame: &mut frame,
            sounds: Some(&mut emit),
        });
        assert_eq!(
            tasks
                .call(
                    (Native::PushAnimation, CallKind::Task),
                    &args,
                    invocation,
                    &mut input,
                    &mut None,
                    NativeServices::default()
                )
                .unwrap(),
            Some(CallResult::Pending(1))
        );
        assert!(
            !tasks
                .poll(
                    1,
                    &args,
                    Invocation {
                        elapsed: Some(1),
                        ..invocation
                    },
                    &mut input,
                    &mut None,
                    NativeServices::default()
                )
                .unwrap()
        );
    }
    assert_eq!(sounds.len(), 1);
    animation.set_loop_count(1).unwrap();
    let vm = contract_vm(Native::PushAnimation, CallKind::Task, &[7, 2]);
    let tokens = BTreeMap::from([(1, 100)]);
    assert!(
        NativeTasks::from_snapshot(
            tasks.snapshot(),
            &vm,
            &tokens,
            NativeTaskBindings::default()
        )
        .is_err()
    );
    let mut invalid_group = tasks.snapshot();
    invalid_group.tasks[0].state = Task::Animation {
        group: 32_768,
        started: true,
    };
    assert!(
        NativeTasks::from_snapshot(
            invalid_group,
            &vm,
            &tokens,
            NativeTaskBindings {
                animation: Some(&animation),
                ..Default::default()
            },
        )
        .is_err()
    );
    let mut restored = NativeTasks::from_snapshot(
        tasks.snapshot(),
        &vm,
        &tokens,
        NativeTaskBindings {
            animation: Some(&animation),
            ..Default::default()
        },
    )
    .unwrap();
    let before = serde_json::to_value(animation.snapshot()).unwrap();
    sounds.clear();
    let mut emit = |sound| {
        sounds.push(sound);
        Ok(())
    };
    assert!(
        !restored
            .poll(
                100,
                &args,
                Invocation {
                    elapsed: Some(2),
                    ..invocation
                },
                &mut Some(AnimationCall {
                    animation: &mut animation,
                    ticks: 1,
                    frame: &mut frame,
                    sounds: Some(&mut emit)
                }),
                &mut None,
                NativeServices::default()
            )
            .unwrap()
    );
    assert_eq!(serde_json::to_value(animation.snapshot()).unwrap(), before);
    assert!(sounds.is_empty());

    let replacement_data = Animations {
        metadata: json!({"actors":[{
            "script_name":"ACTOR", "animation_groups":[
                {"group_index":0,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":10},{"opcode":2,"value":0}]}
            ]
        }]}),
        ..data
    };
    let mut replacement =
        ActorAnimation::from_asset(&replacement_data, "ACTOR", AnimationGroup::PANIC).unwrap();
    assert!(!replacement.has_group(AnimationGroup::IDLE_LEDGE));
    let before = serde_json::to_value(replacement.snapshot()).unwrap();
    let mut rebound = NativeTasks::from_snapshot(
        tasks.snapshot(),
        &vm,
        &tokens,
        NativeTaskBindings {
            animation: Some(&replacement),
            ..Default::default()
        },
    )
    .unwrap();
    let mut emit = |sound| {
        sounds.push(sound);
        Ok(())
    };
    for (native, token) in [(&mut tasks, 1), (&mut rebound, 100)] {
        assert!(
            native
                .poll(
                    token,
                    &args,
                    Invocation {
                        elapsed: Some(2),
                        ..invocation
                    },
                    &mut Some(AnimationCall {
                        animation: &mut replacement,
                        ticks: 1,
                        frame: &mut frame,
                        sounds: Some(&mut emit)
                    }),
                    &mut None,
                    NativeServices::default(),
                )
                .unwrap()
        );
        assert!(native.snapshot().tasks.is_empty());
        assert_eq!(
            serde_json::to_value(replacement.snapshot()).unwrap(),
            before
        );
    }
    assert!(sounds.is_empty());
}

#[test]
fn duplicate_tokens_and_paused_vm_slots_are_checked_with_two_native_tasks() {
    let mut program = (*code(Native::Wait, CallKind::Multitask, &[4])).clone();
    let call = program.steps[&0].operation.clone();
    program.steps.insert(
        1,
        Step {
            next: 2,
            operation: call,
        },
    );
    program.steps.insert(
        2,
        Step {
            next: 3,
            operation: Operation::End { target: 0 },
        },
    );
    let program = Arc::new(program);
    let sources = BTreeMap::from([(CodeOrigin(10), Arc::clone(&program))]);
    let mut vm = Runtime::from_shared(program, CodeOrigin(10), vec![], "two TEST".into()).unwrap();
    let mut host = NativeHost::default();
    vm.invoke_body(Thread::Main, &mut host, &mut [], 20)
        .unwrap();
    let mut document = serde_json::to_value(vm.snapshot(&sources).unwrap()).unwrap();
    document["state"]["task_pause"][0] = json!(1);
    let saved: Snapshot = serde_json::from_value(document).unwrap();
    let snapshot = host.native.snapshot();
    assert_eq!(snapshot.tasks.len(), 2);
    assert!(
        NativeTasks::from_snapshot(
            snapshot.clone(),
            &saved,
            &BTreeMap::from([(1, 100), (2, 100)]),
            NativeTaskBindings::default()
        )
        .is_err()
    );
    let mut duplicate = snapshot.clone();
    duplicate.tasks[1].token = 1;
    assert!(
        NativeTasks::from_snapshot(
            duplicate,
            &saved,
            &BTreeMap::from([(1, 100), (2, 200)]),
            NativeTaskBindings::default()
        )
        .is_err()
    );
    let tokens = BTreeMap::from([(1, 100), (2, 200)]);
    let native =
        NativeTasks::from_snapshot(snapshot, &saved, &tokens, NativeTaskBindings::default())
            .unwrap();
    let mut restored = Runtime::from_snapshot(
        CodeOrigin(10),
        saved,
        &sources,
        &tokens,
        "two restored TEST".into(),
    )
    .unwrap();
    let mut host = NativeHost {
        native,
        ..Default::default()
    };
    restored
        .invoke_tasks_timed(&mut host, &mut [], 256)
        .unwrap();
    assert_eq!(host.polls, 1);
    assert_eq!(host.calls, 0);
    assert_eq!(restored.active_tasks(), 2);
}

#[test]
fn same_shape_wrong_native_variant_is_rejected() {
    let (vm, host, sources) = begin(Native::WaitOnTasks, &[]);
    let snapshot = one(Task::Blocking);
    let error = NativeTasks::from_snapshot(
        snapshot,
        &vm.snapshot(&sources).unwrap(),
        &BTreeMap::from([(1, 100)]),
        NativeTaskBindings::default(),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("variant WaitNonMulti differs from VM call WaitOnTasks"));
    assert_eq!(host.native.tasks.len(), 1);
}

#[test]
fn empty_restore_preserves_allocator_history_and_exhaustion() {
    let program = code(Native::Wait, CallKind::Task, &[4]);
    let sources = BTreeMap::from([(CodeOrigin(10), Arc::clone(&program))]);
    let vm = Runtime::from_shared(program, CodeOrigin(10), vec![], "empty TEST".into()).unwrap();
    let saved = vm.snapshot(&sources).unwrap();
    for (next, expected) in [(40, Some(41)), (u64::MAX, None)] {
        let native = NativeTasks::from_snapshot(
            NativeTasksSnapshot {
                version: 1,
                next,
                tasks: vec![],
            },
            &saved,
            &BTreeMap::new(),
            NativeTaskBindings::default(),
        )
        .unwrap();
        let mut host = NativeHost {
            native,
            ..Default::default()
        };
        let result = host.call(
            &Target::Me,
            CallKind::Task,
            Native::Wait,
            &[Argument::Integer(4)],
            Invocation {
                elapsed: Some(0),
                unpaused_tasks: 0,
                unpaused_blocking_tasks: 0,
            },
            &mut [],
        );
        if let Some(token) = expected {
            assert_eq!(result.unwrap(), CallResult::Pending(token));
        } else {
            assert!(format!("{:#}", result.unwrap_err()).contains("identity exhausted"));
            assert!(host.native.tasks.is_empty());
        }
    }
}

#[test]
fn frame_wait_restore_preserves_variant_and_reevaluates_operands() {
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: 17,
        metadata: json!({"actors":[{"script_name":"ACTOR","animation_groups":[
            {"group_index":7,"anim_id":1,"anim_type":0,"commands":[
                {"opcode":0,"frame_reference":10},{"opcode":2,"value":0}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let animation = ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::IDLE_LEDGE).unwrap();
    for (name, player) in [
        (Native::WaitAnimFrame, false),
        (Native::WaitPlayerAnimFrame, true),
    ] {
        let (vm, host, sources) = begin(name, &[7, 10]);
        let saved = vm.snapshot(&sources).unwrap();
        let tokens = BTreeMap::from([(1, 100)]);
        let bindings = || NativeTaskBindings {
            animation: Some(&animation),
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&host.native.snapshot()).unwrap();
        let mut native = NativeTasks::from_snapshot(
            serde_json::from_slice(&bytes).unwrap(),
            &saved,
            &tokens,
            bindings(),
        )
        .unwrap();
        let wrong = one(Task::AnimationFrame { player: !player });
        assert!(NativeTasks::from_snapshot(wrong, &saved, &tokens, bindings()).is_err());
        if !player {
            assert!(
                NativeTasks::from_snapshot(
                    host.native.snapshot(),
                    &saved,
                    &tokens,
                    NativeTaskBindings::default()
                )
                .is_err()
            );
        }
        let inputs = || NativeServices {
            frame_wait: Some(crate::script::tasks::FrameWaitCall {
                receiver: Ok((7, -1, 5)),
                player: Ok(Some((7, -1, 5))),
            }),
            ..Default::default()
        };
        let invocation = Invocation {
            elapsed: Some(1),
            unpaused_tasks: 1,
            unpaused_blocking_tasks: 1,
        };
        assert!(
            !native
                .poll(
                    100,
                    &[Argument::Integer(7), Argument::Integer(10)],
                    invocation,
                    &mut None,
                    &mut None,
                    inputs()
                )
                .unwrap()
        );
        assert!(
            native
                .poll(
                    100,
                    &[Argument::Integer(7), Argument::Integer(5)],
                    invocation,
                    &mut None,
                    &mut None,
                    inputs()
                )
                .unwrap()
        );
    }
}
