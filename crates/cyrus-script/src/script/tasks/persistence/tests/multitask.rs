//! Multitask contracts.
use super::*;

/// Installed item scripts issue `RTXp`, `RTX` and the object pan and location camera natives as
/// multitasks: the same handler without blocking the script. Encodings the installed scripts
/// never use stay rejected.
#[test]
fn speech_and_camera_natives_accept_multitask_encoding() {
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let args = [Argument::Integer(i32::from_le_bytes(*b"TEST"))];
    let accepted = |function: Native, kind: CallKind| {
        let result = NativeTasks::default().call(
            (function, kind),
            &args,
            invocation,
            &mut None,
            &mut None,
            NativeServices::default(),
        );
        !result
            .err()
            .is_some_and(|error| format!("{error:#}").contains("encoding"))
    };
    for function in [Native::RTXp, Native::Rtx, Native::ShowCyrusPanLoc] {
        assert!(accepted(function, CallKind::Task), "{function} task");
        assert!(
            accepted(function, CallKind::Multitask),
            "{function} multitask"
        );
    }
    assert!(!accepted(Native::RTXp, CallKind::Function));
    assert!(!accepted(Native::ShowPlayerPan, CallKind::Multitask));
}

#[test]
fn dialogue_and_camera_multitasks_restore_without_changing_saved_continuations() {
    let dialogue = dialogue();
    let cases = [
        (
            Native::Rtx,
            vec![0],
            Task::SpeakerDialogue(Speech::default()),
        ),
        (
            Native::RTXp,
            vec![0],
            Task::PlayerDialogue { started: true },
        ),
        (
            Native::ShowObjPan,
            vec![0, 0, 0, 20],
            Task::ObjectPan {
                command: crate::script::camera::ObjectPanCommand::Object,
                counter: 7,
                pan: None,
            },
        ),
        (
            Native::ShowObj,
            vec![0, 0, 0],
            Task::ShowLocation {
                command: crate::script::camera::LocationCommand::Object,
                counter: 9,
            },
        ),
    ];
    for (name, arguments, task) in cases {
        for kind in [CallKind::Task, CallKind::Multitask] {
            let vm = contract_vm(name, kind, &arguments);
            let saved = one(task);
            let expected = serde_json::to_value(&saved).unwrap()["tasks"][0]["state"].clone();
            let restored = NativeTasks::from_snapshot(
                saved,
                &vm,
                &BTreeMap::from([(1, 100)]),
                NativeTaskBindings {
                    dialogue: Some(&dialogue),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{name} {kind:?}: {error:#}"));
            assert_eq!(
                serde_json::to_value(restored.snapshot()).unwrap()["tasks"][0]["state"],
                expected
            );
        }
    }
}

#[test]
fn installed_play_animation_restores_its_pending_slot_only_with_an_animation_binding() {
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR", "animation_groups":[
            {"group_index":0,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]},
            {"group_index":10,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":10},{"opcode":2,"value":0}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let program = code(Native::PlayAnimation, CallKind::Multitask, &[10, 0]);
    let sources = BTreeMap::from([(CodeOrigin(10), Arc::clone(&program))]);
    let mut runtime = Runtime::from_shared(program, CodeOrigin(10), vec![], "BAT".into()).unwrap();
    let mut host = NativeHost {
        animation: Some(ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap()),
        ..Default::default()
    };
    runtime
        .invoke_body(Thread::Main, &mut host, &mut [], 20)
        .unwrap();
    let saved = runtime.snapshot(&sources).unwrap();
    let native = host.native.snapshot();
    let tokens = BTreeMap::from([(1, 100)]);
    let error = NativeTasks::from_snapshot(
        native.clone(),
        &saved,
        &tokens,
        NativeTaskBindings::default(),
    )
    .err()
    .unwrap();
    assert!(format!("{error:#}").contains("PlayAnimation request animation owner unavailable"));
    let native = NativeTasks::from_snapshot(
        native,
        &saved,
        &tokens,
        NativeTaskBindings {
            animation: host.animation.as_ref(),
            ..Default::default()
        },
    )
    .unwrap();
    let mut restored = Runtime::from_snapshot(
        CodeOrigin(10),
        saved,
        &sources,
        &tokens,
        "restored BAT".into(),
    )
    .unwrap();
    let mut host = NativeHost {
        native,
        animation: host.animation,
        animation_frame: host.animation_frame,
        ..Default::default()
    };
    for _ in 0..8 {
        restored
            .invoke_tasks_timed(&mut host, &mut [], 256)
            .unwrap();
        restored
            .invoke_body(Thread::Main, &mut host, &mut [], 20)
            .unwrap();
        assert_eq!(
            restored
                .snapshot(&sources)
                .unwrap()
                .task_tokens()
                .collect::<Vec<_>>(),
            [100]
        );
        assert_eq!(
            host.animation.as_ref().unwrap().current_group(),
            Some(AnimationGroup::MISC1)
        );
    }
}
