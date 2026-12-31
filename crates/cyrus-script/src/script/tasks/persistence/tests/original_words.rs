//! Original words contracts.
use super::*;

#[test]
fn original_ambient_rtx_resolves_the_cleared_cache_on_its_first_resumed_poll() {
    use crate::script::tasks::{AmbientCall, PlayerDialogueCall};
    use crate::script::{DialogueLine, DialogueSource, ScriptActorId};
    use std::{cell::Cell, task::Poll};

    #[derive(Debug, Default)]
    struct Source {
        lookups: Cell<usize>,
        updates: Cell<usize>,
    }
    impl DialogueSource for Source {
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> Result<Poll<Option<DialogueLine>>> {
            self.lookups.set(self.lookups.get() + 1);
            Ok(if self.lookups.get() == 1 {
                Poll::Pending
            } else {
                Poll::Ready(Some(DialogueLine {
                    text: "ambient clip".into(),
                    sample: Some(9),
                    lifetime: 100,
                }))
            })
        }
        fn stop_sample(&self, _: u8) -> Result<()> {
            panic!("a cleared original sample must not be stopped again")
        }
        fn update_ambient_rtx(
            &self,
            sample: u8,
            position: [i32; 3],
            volume_offset: i32,
            killed: bool,
        ) -> Result<bool> {
            assert_eq!(sample, 9);
            assert_eq!(position, [1, 2, 3]);
            assert_eq!(volume_offset, 40);
            assert!(!killed);
            self.updates.set(self.updates.get() + 1);
            Ok(self.updates.get() == 1)
        }
    }
    let vm = contract_vm(Native::AmbientRtx, CallKind::Multitask, &[123, 40, 0]);
    for sample in [0, 3, u32::MAX] {
        let source = Source::default();
        let mut owner =
            crate::script::DialogueState::from_original_load(dialogue().settings()).unwrap();
        let before = serde_json::to_value(owner.snapshot()).unwrap();
        let mut tasks = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [sample, 0, 0, 0])]),
            NativeTaskBindings {
                dialogue: Some(&owner),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(source.lookups.get(), 0);
        let ambient = AmbientCall {
            driver: None,
            reset: Some(false),
            position: Some([1, 2, 3]),
            excluded: Some(false),
            killed: Some(false),
            generation: 1,
            actor_index: 0,
        };
        let arguments = [123, 40, 0].map(Argument::Integer);
        for expected in [false, false, true] {
            assert_eq!(
                tasks
                    .poll(
                        1,
                        &arguments,
                        Invocation {
                            elapsed: Some(37),
                            unpaused_tasks: 1,
                            unpaused_blocking_tasks: 0,
                        },
                        &mut None,
                        &mut None,
                        NativeServices {
                            ambient: Some(&ambient),
                            dialogue: Some(&mut owner),
                            player_dialogue: Some(PlayerDialogueCall {
                                source: Some(&source),
                                player: None,
                                reset: Some(false),
                                speaker: ScriptActorId {
                                    generation: 1,
                                    index: 0
                                },
                                speaker_distance: Ok(0),
                                player_distance: Ok(0),
                                player_is_receiver: false,
                            }),
                            ..Default::default()
                        },
                    )
                    .unwrap(),
                expected
            );
        }
        assert_eq!(source.lookups.get(), 2);
        assert_eq!(source.updates.get(), 2);
        assert_eq!(serde_json::to_value(owner.snapshot()).unwrap(), before);
    }
    let cleared = crate::script::DialogueState::from_original_load(dialogue().settings()).unwrap();
    for words in [[16, 0, 0, 0], [3, 1, 0, 0]] {
        assert!(
            NativeTasks::from_original_with_words(
                &vm,
                &BTreeMap::from([(1, words)]),
                NativeTaskBindings {
                    dialogue: Some(&cleared),
                    ..Default::default()
                },
            )
            .is_err()
        );
    }
    assert!(
        NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [3, 0, 0, 0])]),
            NativeTaskBindings::default(),
        )
        .is_err()
    );
}

#[test]
fn original_wait_factory_resumes_native_elapsed_without_starting_the_call() {
    let (mut vm, mut host, sources) = begin(Native::Wait, &[4]);
    vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    let saved = vm.snapshot(&sources).unwrap();
    let native = NativeTasks::from_original(&saved, NativeTaskBindings::default()).unwrap();
    let tokens = saved.task_tokens().map(|token| (token, token)).collect();
    let mut restored = Runtime::from_snapshot(
        CodeOrigin(10),
        saved,
        &sources,
        &tokens,
        "original native TEST".into(),
    )
    .unwrap();
    let mut restored_host = NativeHost {
        native,
        ..Default::default()
    };
    assert_eq!(restored_host.polls, 0);
    restored
        .invoke_tasks_timed(&mut restored_host, &mut [], 256)
        .unwrap();
    assert_eq!(restored_host.polls, 1);
    assert_eq!(restored_host.calls, 0);
    assert_eq!(restored.active_tasks(), 1);
    restored
        .invoke_tasks_timed(&mut restored_host, &mut [], 256)
        .unwrap();
    assert_eq!(restored.active_tasks(), 0);
    assert_eq!(restored_host.calls, 0);
}

#[test]
fn original_native_factory_validates_contracts_and_rejects_unbound_state() {
    for (name, arguments) in [
        (Native::Wait, vec![24]),
        (Native::WaitOnTasks, vec![]),
        (Native::MoveMarker, vec![0, 1]),
        (Native::MoveNodeMarker, vec![0, 1]),
        (Native::MoveToLocation, vec![0, 8]),
        (Native::SyncWithGroup, vec![3]),
        (Native::SyncWithUser, vec![2]),
        (Native::ProjectileAI, vec![]),
    ] {
        let vm = contract_vm(name, CallKind::Task, &arguments);
        assert!(NativeTasks::from_original(&vm, NativeTaskBindings::default()).is_ok());
    }
    let unsupported = contract_vm(Native::RotateByAxis, CallKind::Task, &[1, 1, 5]);
    assert!(
        NativeTasks::from_original(&unsupported, NativeTaskBindings::default())
            .unwrap_err()
            .to_string()
            .contains("RotateByAxis")
    );
    let wrong_arity = contract_vm(Native::Wait, CallKind::Task, &[]);
    assert!(NativeTasks::from_original(&wrong_arity, NativeTaskBindings::default()).is_err());
}

#[test]
fn original_wander_words_restore_signed_speed_and_low_word_phase() {
    let vm = contract_vm(Native::WanderToLocation, CallKind::Multitask, &[0, 4]);
    let upper_phase = u32::from(u16::MAX) << u16::BITS;
    for (phase, started) in [(0, false), (1, true), (2, true), (upper_phase, false)] {
        let native = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [17, (-81i32) as u32, 29, phase])]),
            NativeTaskBindings::default(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(native.snapshot()).unwrap()["tasks"][0]["state"],
            json!({"WanderLocation":{"started":started,"speed":-81}})
        );
        let restored = NativeTasks::from_snapshot(
            native.snapshot(),
            &vm,
            &BTreeMap::from([(1, 1)]),
            NativeTaskBindings::default(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(restored.snapshot()).unwrap(),
            serde_json::to_value(native.snapshot()).unwrap()
        );
    }
    assert!(NativeTasks::from_original(&vm, NativeTaskBindings::default()).is_err());
    for words in [BTreeMap::new(), BTreeMap::from([(2, [0; 4])])] {
        assert!(
            NativeTasks::from_original_with_words(&vm, &words, NativeTaskBindings::default())
                .is_err()
        );
    }
}

#[test]
fn original_face_player_restores_without_starting_or_reading_unused_words() {
    let vm = contract_vm(Native::FacePlayer, CallKind::Task, &[10]);
    let restored = NativeTasks::from_original_with_words(
        &vm,
        &BTreeMap::from([(1, [17, 29, 41, 53])]),
        NativeTaskBindings::default(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(restored.snapshot()).unwrap()["tasks"][0]["state"],
        json!("FacePlayer")
    );
    assert!(NativeTasks::from_original(&vm, NativeTaskBindings::default()).is_ok());
}

#[test]
fn original_walk_forward_restores_without_reading_unused_words() {
    let vm = contract_vm(Native::WalkForward, CallKind::Task, &[10]);
    let native = NativeTasks::from_original_with_words(
        &vm,
        &BTreeMap::from([(1, [17, 29, 41, 53])]),
        NativeTaskBindings::default(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(native.snapshot()).unwrap()["tasks"][0]["state"],
        json!("WalkForward")
    );
    assert!(NativeTasks::from_original(&vm, NativeTaskBindings::default()).is_ok());
}

#[test]
fn original_location_camera_retains_its_counter_without_starting_the_camera() {
    let vm = contract_vm(Native::ShowObjLoc, CallKind::Task, &[10, 20, 30]);
    for counter in [0, 1, 2, u32::MAX] {
        let native = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [counter, 17, 29, 41])]),
            NativeTaskBindings::default(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(native.snapshot()).unwrap()["tasks"][0]["state"],
            json!({"ShowLocation":{"command":"ObjectLoc","counter":counter}})
        );
        let rebound = NativeTasks::from_snapshot(
            native.snapshot(),
            &vm,
            &BTreeMap::from([(1, 1)]),
            NativeTaskBindings::default(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(rebound.snapshot()).unwrap(),
            serde_json::to_value(native.snapshot()).unwrap()
        );
    }
    assert!(NativeTasks::from_original(&vm, NativeTaskBindings::default()).is_err());
    assert!(
        NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(2, [0; 4])]),
            NativeTaskBindings::default(),
        )
        .is_err()
    );
}

#[test]
fn original_animated_dialogue_retains_cycle_and_cleared_service_owners() {
    use cyrus_assets::animation::Animations;
    let data = Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR","animation_groups":[
            {"group_index":0,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let animation = ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap();
    let owner = crate::script::DialogueState::from_original_load(dialogue().settings()).unwrap();
    let animation_before = serde_json::to_value(animation.snapshot()).unwrap();
    let dialogue_before = serde_json::to_value(owner.snapshot()).unwrap();
    let vm = contract_vm(Native::RtxAnim, CallKind::Task, &[123, 10, 11, 12]);
    let bindings = || NativeTaskBindings {
        animation: Some(&animation),
        dialogue: Some(&owner),
        ..Default::default()
    };
    for (record, index, lookup) in [
        (0, 0, "Idle"),
        (1, 0, "Done"),
        (0, 2, "Done"),
        (19, 1, "Done"),
    ] {
        let packed = (index << u16::BITS) | record;
        let native = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [u32::MAX, packed, 17, 29])]),
            bindings(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(native.snapshot()).unwrap()["tasks"][0]["state"],
            json!({"SpeakerAnimation":{"speech":{"record":record,"sample":null,"lookup":lookup},"index":index,"player":false}})
        );
        let rebound = NativeTasks::from_snapshot(
            native.snapshot(),
            &vm,
            &BTreeMap::from([(1, 1)]),
            bindings(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(rebound.snapshot()).unwrap(),
            serde_json::to_value(native.snapshot()).unwrap()
        );
    }
    for words in [[16, 1, 0, 0], [0, 20, 0, 0], [0, 3 << u16::BITS, 0, 0]] {
        assert!(
            NativeTasks::from_original_with_words(&vm, &BTreeMap::from([(1, words)]), bindings(),)
                .is_err()
        );
    }
    assert!(
        NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [0, 1, 0, 0])]),
            NativeTaskBindings::default(),
        )
        .is_err()
    );
    assert!(NativeTasks::from_original(&vm, bindings()).is_err());
    assert_eq!(
        serde_json::to_value(animation.snapshot()).unwrap(),
        animation_before
    );
    assert_eq!(
        serde_json::to_value(owner.snapshot()).unwrap(),
        dialogue_before
    );
}

#[test]
fn original_wander_continues_without_a_callback_or_recomputing_saved_speed() {
    let program = code(Native::WanderToLocation, CallKind::Task, &[0, 0]);
    let sources = BTreeMap::from([(CodeOrigin(10), program)]);
    let saved = contract_vm(Native::WanderToLocation, CallKind::Task, &[0, 0]);
    let native = NativeTasks::from_original_with_words(
        &saved,
        &BTreeMap::from([(1, [0, 1000, 0, 1])]),
        NativeTaskBindings::default(),
    )
    .unwrap();
    let mut runtime = Runtime::from_snapshot(
        CodeOrigin(10),
        saved,
        &sources,
        &BTreeMap::from([(1, 1)]),
        "original wander TEST".into(),
    )
    .unwrap();
    let mut host = NativeHost {
        native,
        position: [100, 200, 2300],
        ..Default::default()
    };
    runtime.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    assert_eq!(host.position, [100, 200, 1300]);
    assert_eq!(runtime.active_tasks(), 1);
    let saved = runtime.snapshot(&sources).unwrap();
    let (mut runtime, mut host) = resume(&saved, host.native.snapshot(), &sources, &host);
    runtime.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    assert_eq!(host.position, [100, 200, 300]);
    assert_eq!(runtime.active_tasks(), 0);
    assert_eq!(host.calls, 0);
    assert_eq!(host.polls, 1);
}

#[test]
fn original_location_camera_resumes_without_replaying_initial_setup() {
    use crate::script::camera::{CameraSettings, CameraState};
    use crate::script::tasks::{CameraCall, CameraTarget};
    let actor = crate::script::ScriptActorId {
        generation: 1,
        index: 0,
    };
    let vm = contract_vm(Native::ShowObjLoc, CallKind::Task, &[10, 20, 30]);
    for (counter, elapsed) in [(1, 0), (1, 37), (0, 37), (u32::MAX, 0)] {
        let mut tasks = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [counter, 17, 29, 41])]),
            NativeTaskBindings::default(),
        )
        .unwrap();
        let mut camera = CameraState::new(&CameraSettings::default(), actor, actor, 0).unwrap();
        let mut expected = camera.clone();
        expected.release_scripted(0, elapsed);
        assert!(
            tasks
                .poll(
                    1,
                    &[10, 20, 30].map(Argument::Integer),
                    Invocation {
                        elapsed: Some(elapsed),
                        unpaused_tasks: 1,
                        unpaused_blocking_tasks: 0,
                    },
                    &mut None,
                    &mut None,
                    NativeServices {
                        camera: Some(CameraCall {
                            state: &mut camera,
                            requested_slot: Err("unused requested slot".into()),
                            bound_pose: Err("unused bound pose".into()),
                            receiver: Ok(CameraTarget {
                                actor,
                                camera_move: 0,
                                pan_type: 0,
                                offsets: [0; 6],
                                pose: Ok(([100, 200, 300], [0; 3])),
                                selected_bound_position: Err("unused bound position".into()),
                                holding_weapon: Err("unused weapon state".into()),
                            }),
                            selected_player: Err("unused selected player".into()),
                            update: None,
                        }),
                        ..Default::default()
                    },
                )
                .unwrap()
        );
        assert_eq!(
            serde_json::to_value(camera.snapshot()).unwrap(),
            serde_json::to_value(expected.snapshot()).unwrap()
        );
    }
}

#[test]
fn original_animated_dialogue_resumes_without_replaying_speech_or_animation() {
    use crate::script::tasks::{AnimationCall, PlayerDialogueCall};
    use crate::script::{DialogueSource, ScriptActorId};
    #[derive(Debug)]
    struct Source;
    impl DialogueSource for Source {
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> Result<std::task::Poll<Option<crate::script::DialogueLine>>> {
            panic!("a resumed animated line must not repeat its label lookup")
        }
        fn stop_sample(&self, _: u8) -> Result<()> {
            panic!("a cleared original sample must not be stopped again")
        }
        fn update_ambient_rtx(&self, _: u8, _: [i32; 3], _: i32, _: bool) -> Result<bool> {
            panic!("animated dialogue must not update ambient playback")
        }
    }
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR","animation_groups":[
            {"group_index":0,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let vm = contract_vm(Native::RtxAnim, CallKind::Task, &[123, 10, 11, 12]);
    for (record, index, elapsed) in [(1, 0, 0), (1, 0, 37), (0, 2, 0), (19, 1, 37)] {
        let mut animation =
            ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap();
        let mut owner =
            crate::script::DialogueState::from_original_load(dialogue().settings()).unwrap();
        let mut tasks = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(1, [0, (index << u16::BITS) | record, 17, 29])]),
            NativeTaskBindings {
                animation: Some(&animation),
                dialogue: Some(&owner),
                ..Default::default()
            },
        )
        .unwrap();
        let animation_before = serde_json::to_value(animation.snapshot()).unwrap();
        let dialogue_before = serde_json::to_value(owner.snapshot()).unwrap();
        let mut frame = None;
        assert!(
            tasks
                .poll(
                    1,
                    &[123, 10, 11, 12].map(Argument::Integer),
                    Invocation {
                        elapsed: Some(elapsed),
                        unpaused_tasks: 1,
                        unpaused_blocking_tasks: 0,
                    },
                    &mut Some(AnimationCall {
                        animation: &mut animation,
                        ticks: 1,
                        frame: &mut frame,
                        sounds: None,
                    }),
                    &mut None,
                    NativeServices {
                        dialogue: Some(&mut owner),
                        player_dialogue: Some(PlayerDialogueCall {
                            source: Some(&Source),
                            player: None,
                            reset: Some(false),
                            speaker: ScriptActorId {
                                generation: 1,
                                index: 0
                            },
                            speaker_distance: Ok(0),
                            player_distance: Err("unused player distance".into()),
                            player_is_receiver: false,
                        }),
                        ..Default::default()
                    },
                )
                .unwrap()
        );
        assert!(frame.is_none());
        assert_eq!(
            serde_json::to_value(animation.snapshot()).unwrap(),
            animation_before
        );
        assert_eq!(
            serde_json::to_value(owner.snapshot()).unwrap(),
            dialogue_before
        );
    }
}

#[test]
fn original_wander_unstarted_phase_computes_speed_on_first_resumed_poll() {
    let program = code(Native::WanderToLocation, CallKind::Task, &[0, 4]);
    let sources = BTreeMap::from([(CodeOrigin(10), program)]);
    let saved = contract_vm(Native::WanderToLocation, CallKind::Task, &[0, 4]);
    let native = NativeTasks::from_original_with_words(
        &saved,
        &BTreeMap::from([(1, [0, 9999, 0, u32::from(u16::MAX) << u16::BITS])]),
        NativeTaskBindings::default(),
    )
    .unwrap();
    let mut runtime = Runtime::from_snapshot(
        CodeOrigin(10),
        saved,
        &sources,
        &BTreeMap::from([(1, 1)]),
        "unstarted original wander TEST".into(),
    )
    .unwrap();
    let mut host = NativeHost {
        native,
        position: [100, 200, 4300],
        ..Default::default()
    };
    runtime.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    assert_eq!(host.position, [100, 200, 3300]);
    assert_eq!(host.calls, 0);
    assert_eq!(host.polls, 1);
    assert_eq!(
        serde_json::to_value(host.native.snapshot()).unwrap()["tasks"][0]["state"],
        json!({"WanderLocation":{"started":true,"speed":1000}})
    );
}

#[test]
fn original_spatial_words_resume_the_saved_target_on_the_first_update() {
    let (mut vm, mut host, sources) = begin(Native::MoveByAxis, &[0, 4096, 8]);
    vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    let saved = vm.snapshot(&sources).unwrap();
    let token = saved.task_tokens().next().unwrap();
    let words = BTreeMap::from([(token, [8192, 0, 0, 0])]);
    let native =
        NativeTasks::from_original_with_words(&saved, &words, NativeTaskBindings::default())
            .unwrap();
    let tokens = BTreeMap::from([(token, token)]);
    let mut restored = Runtime::from_snapshot(
        CodeOrigin(10),
        saved.clone(),
        &sources,
        &tokens,
        "original spatial TEST".into(),
    )
    .unwrap();
    let mut restored_host = NativeHost {
        native,
        position: [8000, 0, 0],
        ..Default::default()
    };
    restored
        .invoke_tasks_timed(&mut restored_host, &mut [], 256)
        .unwrap();
    assert_eq!(restored_host.position, [8192, 0, 0]);
    assert_eq!(restored_host.calls, 0);
    assert_eq!(restored_host.polls, 1);
    let before = serde_json::to_value(restored_host.native.snapshot()).unwrap();
    assert!(
        NativeTasks::from_original_with_words(
            &saved,
            &BTreeMap::new(),
            NativeTaskBindings::default()
        )
        .is_err()
    );
    assert_eq!(
        serde_json::to_value(restored_host.native.snapshot()).unwrap(),
        before
    );
}

#[test]
fn original_spatial_words_preserve_signed_accumulators_and_require_exact_owners() {
    for (function, arguments, words, state) in [
        (
            Native::RotateByAxis,
            vec![1, 256, 8],
            [65536, (-100i32) as u32, 0, 0],
            json!({"Rotation":{"target":65536,"accumulator":-100}}),
        ),
        (
            Native::MoveObjectAxis,
            vec![2, 65536, 8],
            [65536, 7168, 0, 0],
            json!({"ObjectMovement":{"target":65536,"traveled":7168}}),
        ),
    ] {
        let vm = contract_vm(function, CallKind::Multitask, &arguments);
        let token = vm.task_tokens().next().unwrap();
        let native = NativeTasks::from_original_with_words(
            &vm,
            &BTreeMap::from([(token, words)]),
            NativeTaskBindings::default(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(native.snapshot()).unwrap()["tasks"][0]["state"],
            state
        );
        let mut bad = words;
        bad[3] = 1;
        assert!(
            NativeTasks::from_original_with_words(
                &vm,
                &BTreeMap::from([(token, bad)]),
                NativeTaskBindings::default()
            )
            .is_err()
        );
        assert!(
            NativeTasks::from_original_with_words(
                &vm,
                &BTreeMap::from([(token + 1, words)]),
                NativeTaskBindings::default()
            )
            .is_err()
        );
    }
}

#[test]
fn original_ambient_words_require_the_saved_playback_owner() {
    let vm = contract_vm(Native::AmbientSound, CallKind::Multitask, &[3, 40, 0]);
    let token = vm.task_tokens().next().unwrap();
    let words = BTreeMap::from([(token, [3, 0, 0, 0])]);
    assert!(
        NativeTasks::from_original_with_words(&vm, &words, NativeTaskBindings::default()).is_err()
    );
    let channels = BTreeMap::from([(3, 9)]);
    let restored = NativeTasks::from_original_with_words(
        &vm,
        &words,
        NativeTaskBindings {
            ambient_channels: Some(&channels),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(restored.snapshot()).unwrap()["tasks"][0]["state"],
        json!({"Ambient":{"channel":9}})
    );
    let absent = BTreeMap::from([(token, [u32::MAX, 0, 0, 0])]);
    let restored =
        NativeTasks::from_original_with_words(&vm, &absent, NativeTaskBindings::default()).unwrap();
    assert_eq!(
        serde_json::to_value(restored.snapshot()).unwrap()["tasks"][0]["state"],
        json!({"Ambient":{"channel":null}})
    );
}

#[test]
fn original_push_animation_restores_slot_phase_against_saved_receiver_playback() {
    use cyrus_assets::animation::Animations;
    use cyrus_world::animation::OriginalPlaybackRestore;
    let data = Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR","animation_groups":[
            {"group_index":0,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]},
            {"group_index":10,"anim_id":1,"anim_type":1,"commands":[{"opcode":0,"frame_reference":10},{"opcode":0,"frame_reference":11},{"opcode":1}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    for started in [0, 1] {
        let vm = contract_vm(Native::PushAnimation, CallKind::Task, &[10, 2]);
        let words = BTreeMap::from([(1, [started, 0, 0, 0])]);
        let mut animation =
            ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap();
        let mut header = [0u8; 37];
        header[..2].copy_from_slice(&10i16.to_le_bytes());
        header[2..4].copy_from_slice(&(-1i16).to_le_bytes());
        header[4] = 1;
        header[7] = 1;
        header[8] = 1;
        header[15] = 4;
        header[16] = 255;
        let saved_playback = rgpre::import::savegame::SaveAnimationPlayback::from(&header);
        assert_eq!(
            animation.restore_original(&saved_playback).unwrap(),
            OriginalPlaybackRestore::Restored { frame: Some(10) }
        );
        let before = serde_json::to_value(animation.snapshot()).unwrap();
        let native = NativeTasks::from_original_with_words(
            &vm,
            &words,
            NativeTaskBindings {
                animation: Some(&animation),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(serde_json::to_value(animation.snapshot()).unwrap(), before);
        let program = code(Native::PushAnimation, CallKind::Task, &[10, 2]);
        let sources = BTreeMap::from([(CodeOrigin(10), program)]);
        let mut runtime = Runtime::from_snapshot(
            CodeOrigin(10),
            vm.clone(),
            &sources,
            &BTreeMap::from([(1, 1)]),
            "restored animation".into(),
        )
        .unwrap();
        let mut host = NativeHost {
            native,
            animation: Some(animation),
            ..Default::default()
        };
        runtime.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
        assert_eq!(host.calls, 0);
        assert_eq!(host.polls, 1);
        assert_eq!(runtime.active_tasks(), 1);
        let after = serde_json::to_value(host.animation.as_ref().unwrap().snapshot()).unwrap();
        if started == 1 {
            assert_eq!(after, before);
        }
        assert_eq!(
            host.animation
                .as_ref()
                .unwrap()
                .record_field(cyrus_world::animation::PlaybackField::LoopCount)
                .unwrap(),
            if started == 0 { 2 } else { 4 }
        );
        for bad in [[2, 0, 0, 0], [started, 1, 0, 0]] {
            assert!(
                NativeTasks::from_original_with_words(
                    &vm,
                    &BTreeMap::from([(1, bad)]),
                    NativeTaskBindings {
                        animation: host.animation.as_ref(),
                        ..Default::default()
                    }
                )
                .is_err()
            );
        }
    }
}

#[test]
fn original_rtx_retains_words_but_never_recreates_a_cleared_line() {
    use crate::script::{DialogueLine, DialogueSource, ScriptActorId};
    #[derive(Debug)]
    struct Source;
    impl DialogueSource for Source {
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> Result<std::task::Poll<Option<DialogueLine>>> {
            panic!("saved RTX must not repeat lookup")
        }
        fn stop_sample(&self, _: u8) -> Result<()> {
            Ok(())
        }
        fn update_ambient_rtx(&self, _: u8, _: [i32; 3], _: i32, _: bool) -> Result<bool> {
            panic!("saved RTX must not start audio")
        }
    }
    let vm = contract_vm(Native::Rtx, CallKind::Task, &[123]);
    let words = BTreeMap::from([(1, [2, 1, 0, 0])]);
    let owner = crate::script::DialogueState::from_original_load(dialogue().settings()).unwrap();
    let tasks = NativeTasks::from_original_with_words(
        &vm,
        &words,
        NativeTaskBindings {
            dialogue: Some(&owner),
            ..Default::default()
        },
    )
    .unwrap();
    let before = serde_json::to_value(owner.snapshot()).unwrap();
    struct RestoredHost {
        tasks: NativeTasks,
        owner: crate::script::DialogueState,
        calls: usize,
        polls: usize,
    }
    impl Host for RestoredHost {
        fn call(
            &mut self,
            _: &Target,
            _: CallKind,
            _: Native,
            _: &[Argument],
            _: Invocation,
            _: &mut [i32],
        ) -> Result<CallResult> {
            self.calls += 1;
            anyhow::bail!("saved callback was reissued")
        }
        fn poll(
            &mut self,
            token: u64,
            arguments: &[Argument],
            invocation: Invocation,
            _: &mut [i32],
        ) -> Result<bool> {
            self.polls += 1;
            self.tasks.poll(
                token,
                arguments,
                invocation,
                &mut None,
                &mut None,
                NativeServices {
                    dialogue: Some(&mut self.owner),
                    player_dialogue: Some(super::super::super::PlayerDialogueCall {
                        source: Some(&Source),
                        player: None,
                        reset: Some(false),
                        speaker: ScriptActorId {
                            generation: 1,
                            index: 0,
                        },
                        speaker_distance: Ok(0),
                        player_distance: Ok(0),
                        player_is_receiver: false,
                    }),
                    ..Default::default()
                },
            )
        }
        fn end(&mut self, _: Thread) -> Result<()> {
            Ok(())
        }
    }
    let sources = BTreeMap::from([(CodeOrigin(10), code(Native::Rtx, CallKind::Task, &[123]))]);
    let mut runtime = Runtime::from_snapshot(
        CodeOrigin(10),
        vm.clone(),
        &sources,
        &BTreeMap::from([(1, 1)]),
        "restored RTX".into(),
    )
    .unwrap();
    let mut host = RestoredHost {
        tasks,
        owner,
        calls: 0,
        polls: 0,
    };
    runtime.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    assert_eq!((host.calls, host.polls, runtime.active_tasks()), (0, 1, 0));
    assert_eq!(serde_json::to_value(host.owner.snapshot()).unwrap(), before);
    let mut owner = host.owner;
    owner.begin_line(
        ScriptActorId {
            generation: 1,
            index: 0,
        },
        "must reject live owner".into(),
        Some(1),
        10,
    );
    let before = serde_json::to_value(owner.snapshot()).unwrap();
    assert!(
        NativeTasks::from_original_with_words(
            &vm,
            &words,
            NativeTaskBindings {
                dialogue: Some(&owner),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(serde_json::to_value(owner.snapshot()).unwrap(), before);
}
