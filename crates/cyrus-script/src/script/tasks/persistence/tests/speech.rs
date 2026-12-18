//! Speech contracts.
use super::*;

#[test]
fn external_service_bindings_are_explicit_and_do_not_reset_continuations() {
    let tokens = BTreeMap::from([(1, 100)]);
    let ambient = contract_vm(Native::AmbientSound, CallKind::Multitask, &[3, 40, 0]);
    let state = one(Task::Ambient { channel: Some(3) });
    assert!(
        NativeTasks::from_snapshot(
            state.clone(),
            &ambient,
            &tokens,
            NativeTaskBindings::default()
        )
        .is_err()
    );
    for channels in [
        BTreeMap::new(),
        BTreeMap::from([(3, 16)]),
        BTreeMap::from([(3, 9), (4, 9)]),
    ] {
        assert!(
            NativeTasks::from_snapshot(
                state.clone(),
                &ambient,
                &tokens,
                NativeTaskBindings {
                    ambient_channels: Some(&channels),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    let channels = BTreeMap::from([(3, 9)]);
    let restored = NativeTasks::from_snapshot(
        state,
        &ambient,
        &tokens,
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
    assert!(
        NativeTasks::from_snapshot(
            one(Task::Ambient { channel: Some(16) }),
            &ambient,
            &tokens,
            NativeTaskBindings {
                ambient_channels: Some(&channels),
                ..Default::default()
            }
        )
        .is_err()
    );
    // AmbientRtx rebinds its saved clip slot through the same channel map; a missing binding fails.
    let rtx = contract_vm(Native::AmbientRtx, CallKind::Multitask, &[3, 40, 0]);
    let saved = one(Task::AmbientRtx {
        slot: Some(3),
        lookup: Lookup::Done,
    });
    assert!(
        NativeTasks::from_snapshot(saved.clone(), &rtx, &tokens, NativeTaskBindings::default())
            .is_err()
    );
    let restored = NativeTasks::from_snapshot(
        saved,
        &rtx,
        &tokens,
        NativeTaskBindings {
            ambient_channels: Some(&channels),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(restored.snapshot()).unwrap()["tasks"][0]["state"],
        json!({"AmbientRtx":{"slot":9,"lookup":"Done"}})
    );
    let owner = dialogue();
    for (name, args, state) in [
        (Native::WaitOnDialog, vec![], Task::Dialogue),
        (
            Native::RTXp,
            vec![123],
            Task::PlayerDialogue { started: true },
        ),
        (
            Native::RTXp,
            vec![123],
            Task::PlayerDialogue { started: false },
        ),
        (
            Native::Rtx,
            vec![123],
            Task::SpeakerDialogue(Speech::default()),
        ),
        (
            Native::Rtx,
            vec![123],
            Task::SpeakerDialogue(Speech {
                record: 4,
                sample: Some(3),
                lookup: Lookup::Done,
            }),
        ),
    ] {
        let vm = contract_vm(name, CallKind::Task, &args);
        let snapshot = one(state);
        assert!(
            NativeTasks::from_snapshot(
                snapshot.clone(),
                &vm,
                &tokens,
                NativeTaskBindings::default()
            )
            .is_err()
        );
        let expected = serde_json::to_value(&snapshot).unwrap()["tasks"][0]["state"].clone();
        let restored = NativeTasks::from_snapshot(
            snapshot,
            &vm,
            &tokens,
            NativeTaskBindings {
                dialogue: Some(&owner),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(restored.snapshot()).unwrap()["tasks"][0]["state"],
            expected
        );
        assert!(!owner.line_active(Some(0)));
    }
}

/// `RTX` and `rtxAnim` share one lookup/record/distance path; `rtxAnim` cycles its operands
/// third, fourth, second while the line is active and ends once the line is over and the last
/// requested group is no longer current.
#[test]
fn speaker_tasks_retry_pending_lookups_and_rtx_anim_cycles_its_groups() {
    use crate::script::tasks::{AnimationCall, PlayerDialogueCall};
    use crate::script::{DialogueLine, DialogueSource, ScriptActorId};
    use cyrus_assets::animation::Animations;
    use std::cell::Cell;
    #[derive(Debug)]
    struct Source(Cell<u32>);
    impl DialogueSource for Source {
        fn update_ambient_rtx(&self, _: u8, _: [i32; 3], _: i32, _: bool) -> anyhow::Result<bool> {
            Ok(false)
        }
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> anyhow::Result<std::task::Poll<Option<DialogueLine>>> {
            if self.0.get() != 0 {
                self.0.set(self.0.get() - 1);
                return Ok(std::task::Poll::Pending);
            }
            Ok(std::task::Poll::Ready(Some(DialogueLine {
                text: "line".into(),
                sample: Some(2),
                lifetime: 100,
            })))
        }
        fn stop_sample(&self, _: u8) -> anyhow::Result<()> {
            Ok(())
        }
    }
    let group = |index: u32| {
        json!({"group_index":index,"anim_id":1,"anim_type":0,
            "commands":[{"opcode":0,"frame_reference":10},{"opcode":2,"value":0}]})
    };
    let data = Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR",
            "animation_groups":[group(0), group(11), group(12), group(13),
                {"group_index":5,"anim_id":1,"anim_type":1,"commands":[
                    {"opcode":0,"frame_reference":70},{"opcode":0,"frame_reference":71},{"opcode":1}]}]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    fn speaking<'a>(
        source: &'a Source,
        records: &'a mut crate::script::DialogueState,
    ) -> NativeServices<'a> {
        NativeServices {
            dialogue: Some(records),
            player_dialogue: Some(PlayerDialogueCall {
                source: Some(source),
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
        }
    }
    let invocation = |elapsed| Invocation {
        elapsed: Some(elapsed),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };

    // A pending lookup keeps retrying on later invocations, which no longer have zero elapsed.
    let mut tasks = NativeTasks::default();
    let mut records = dialogue();
    let source = Source(Cell::new(2));
    let args = [Argument::Integer(i32::from_le_bytes(*b"TEST"))];
    assert_eq!(
        tasks
            .call(
                (Native::Rtx, CallKind::Task),
                &args,
                invocation(0),
                &mut None,
                &mut None,
                speaking(&source, &mut records)
            )
            .unwrap(),
        Some(CallResult::Pending(1))
    );
    for elapsed in 1..=2 {
        assert!(
            !tasks
                .poll(
                    1,
                    &args,
                    invocation(elapsed),
                    &mut None,
                    &mut None,
                    speaking(&source, &mut records)
                )
                .unwrap()
        );
    }
    assert!(records.line_active(Some(1)) && !records.line_active(Some(0)));

    // rtxAnim(label, 13, 11, 12): the operands are used third, fourth, second = 11, 12, 13. An
    // unrelated group is current, so each request stays pending and the ascending order replaces it.
    let mut animation = ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap();
    animation.request(AnimationGroup::IDLE_TORCH, 0, 1).unwrap();
    let mut frame = None;
    let mut tasks = NativeTasks::default();
    let mut records = dialogue();
    let source = Source(Cell::new(0));
    let args = [
        Argument::Integer(i32::from_le_bytes(*b"TEST")),
        Argument::Integer(13),
        Argument::Integer(11),
        Argument::Integer(12),
    ];
    let mut input = Some(AnimationCall {
        animation: &mut animation,
        ticks: 1,
        frame: &mut frame,
        sounds: None,
    });
    let state = |input: &Option<AnimationCall<'_, '_>>| {
        let animation = &input.as_ref().unwrap().animation;
        (animation.current_group(), animation.pending_group())
    };
    assert_eq!(
        tasks
            .call(
                (Native::RtxAnim, CallKind::Task),
                &args,
                invocation(0),
                &mut input,
                &mut None,
                speaking(&source, &mut records)
            )
            .unwrap(),
        Some(CallResult::Pending(1))
    );
    // The first request (11) is followed in the same invocation by the cycle step (12).
    assert_eq!(
        state(&input),
        (
            Some(AnimationGroup::from_index(5)),
            Some(AnimationGroup::from_index(12))
        )
    );
    assert!(records.line_active(Some(1)));
    // While the line is active and the requested group is not current, the next operand is requested;
    // the wrap back to 11 cannot replace the higher pending 13.
    for (elapsed, pending) in [(1, 13), (2, 13)] {
        assert!(
            !tasks
                .poll(
                    1,
                    &args,
                    invocation(elapsed),
                    &mut input,
                    &mut None,
                    speaking(&source, &mut records)
                )
                .unwrap()
        );
        assert_eq!(
            state(&input),
            (
                Some(AnimationGroup::from_index(5)),
                Some(AnimationGroup::from_index(pending))
            )
        );
    }
    // Once the line is over and the last requested group (11, after the wrap) is not current, it completes.
    records.clear_line(Some(1));
    assert!(
        tasks
            .poll(
                1,
                &args,
                invocation(3),
                &mut input,
                &mut None,
                speaking(&source, &mut records)
            )
            .unwrap()
    );
}

/// `RTXpAnim` speaks and animates as the selected player: the record is theirs, their animation
/// receives the requests, and only their own distance gates it, however far the receiver is.
#[test]
fn rtxp_anim_speaks_and_animates_as_the_selected_player() {
    use crate::script::tasks::{AnimationCall, PlayerDialogueCall};
    use crate::script::{DialogueLine, DialogueSource, ScriptActorId};
    use cyrus_assets::animation::Animations;
    #[derive(Debug)]
    struct Source;
    impl DialogueSource for Source {
        fn update_ambient_rtx(&self, _: u8, _: [i32; 3], _: i32, _: bool) -> anyhow::Result<bool> {
            Ok(false)
        }
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> anyhow::Result<std::task::Poll<Option<DialogueLine>>> {
            Ok(std::task::Poll::Ready(Some(DialogueLine {
                text: "line".into(),
                sample: Some(2),
                lifetime: 100,
            })))
        }
        fn stop_sample(&self, _: u8) -> anyhow::Result<()> {
            Ok(())
        }
    }
    let group = |index: u32| {
        json!({"group_index":index,"anim_id":1,"anim_type":0,
            "commands":[{"opcode":0,"frame_reference":10},{"opcode":2,"value":0}]})
    };
    let data = Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR",
            "animation_groups":[group(0), group(11), group(12), group(13)]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let receiver = ScriptActorId {
        generation: 1,
        index: 0,
    };
    let player = ScriptActorId {
        generation: 1,
        index: 2,
    };
    fn speaking<'a>(
        records: &'a mut crate::script::DialogueState,
        player_distance: i32,
        players: ScriptActorId,
        receiver: ScriptActorId,
        animation: Option<AnimationCall<'a, 'a>>,
    ) -> NativeServices<'a> {
        NativeServices {
            dialogue: Some(records),
            player_animation: animation,
            player_dialogue: Some(PlayerDialogueCall {
                source: Some(&Source),
                player: Some(players),
                reset: Some(false),
                speaker: receiver,
                // The receiver is far away, which must not matter for RTXpAnim.
                speaker_distance: Ok(99_999),
                player_distance: Ok(player_distance),
                player_is_receiver: false,
            }),
            ..Default::default()
        }
    }
    let invocation = |elapsed| Invocation {
        elapsed: Some(elapsed),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let args = [
        Argument::Integer(i32::from_le_bytes(*b"TEST")),
        Argument::Integer(13),
        Argument::Integer(11),
        Argument::Integer(12),
    ];
    let mut animation = ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::PANIC).unwrap();
    let mut frame = None;
    let mut records = dialogue();
    let mut tasks = NativeTasks::default();
    let result = tasks
        .call(
            (Native::RTXpAnim, CallKind::Task),
            &args,
            invocation(0),
            // The receiver has no animation of its own; the player's serves.
            &mut None,
            &mut None,
            speaking(
                &mut records,
                0,
                player,
                receiver,
                Some(AnimationCall {
                    animation: &mut animation,
                    ticks: 1,
                    frame: &mut frame,
                    sounds: None,
                }),
            ),
        )
        .unwrap();
    assert_eq!(result, Some(CallResult::Pending(1)));
    assert_eq!(animation.current_group(), Some(AnimationGroup::MISC2));
    let snapshot = serde_json::to_value(&records).unwrap();
    assert_eq!(
        snapshot["records"][1]["owner"],
        serde_json::to_value(player).unwrap()
    );
    // Beyond the limit for the player's own distance, the task completes and cuts the line.
    assert!(
        tasks
            .poll(
                1,
                &args,
                invocation(1),
                &mut None,
                &mut None,
                speaking(&mut records, 1601, player, receiver, None)
            )
            .unwrap()
    );
    assert!(!records.line_active(Some(1)));
}

/// `AmbientRtx` starts the label's clip once, creates no dialogue line, updates volume and pan each
/// run with its volume offset and the receiver's killed state, and ends when the clip has finished.
#[test]
fn ambient_rtx_follows_its_clip_without_creating_a_dialogue_line() {
    use crate::script::tasks::{AmbientCall, PlayerDialogueCall};
    use crate::script::{DialogueLine, DialogueSource, ScriptActorId};
    use std::cell::{Cell, RefCell};
    /// Sample slot, receiver position, volume offset and killed state of one run.
    type Update = (u8, [i32; 3], i32, bool);
    #[derive(Debug, Default)]
    struct Source {
        pending: Cell<u32>,
        sample: Cell<Option<u8>>,
        playing: Cell<bool>,
        lookups: Cell<u32>,
        updates: RefCell<Vec<Update>>,
    }
    impl DialogueSource for Source {
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> anyhow::Result<std::task::Poll<Option<DialogueLine>>> {
            self.lookups.set(self.lookups.get() + 1);
            if self.pending.get() != 0 {
                self.pending.set(self.pending.get() - 1);
                return Ok(std::task::Poll::Pending);
            }
            Ok(std::task::Poll::Ready(Some(DialogueLine {
                text: "ignored".into(),
                sample: self.sample.get(),
                lifetime: 100,
            })))
        }
        fn stop_sample(&self, _: u8) -> anyhow::Result<()> {
            Ok(())
        }
        fn update_ambient_rtx(
            &self,
            sample: u8,
            position: [i32; 3],
            offset: i32,
            killed: bool,
        ) -> anyhow::Result<bool> {
            self.updates
                .borrow_mut()
                .push((sample, position, offset, killed));
            Ok(self.playing.get() && !killed)
        }
    }
    fn services<'a>(
        source: &'a Source,
        records: &'a mut crate::script::DialogueState,
        ambient: &'a AmbientCall<'a>,
    ) -> NativeServices<'a> {
        NativeServices {
            ambient: Some(ambient),
            dialogue: Some(records),
            player_dialogue: Some(PlayerDialogueCall {
                source: Some(source),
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
        }
    }
    let alive = AmbientCall {
        driver: None,
        reset: Some(false),
        position: Some([256, 0, -512]),
        excluded: Some(false),
        killed: Some(false),
        generation: 1,
        actor_index: 0,
    };
    let dead = AmbientCall {
        killed: Some(true),
        ..alive
    };
    let invocation = |elapsed| Invocation {
        elapsed: Some(elapsed),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let args = [
        Argument::Integer(i32::from_le_bytes(*b"TEST")),
        Argument::Integer(-7),
        Argument::Integer(0),
    ];
    let call = (Native::AmbientRtx, CallKind::Multitask);

    // A pending lookup retries; the started clip is then followed with the task's offset.
    let source = Source {
        pending: Cell::new(1),
        sample: Cell::new(Some(5)),
        playing: Cell::new(true),
        ..Default::default()
    };
    let mut records = dialogue();
    let mut tasks = NativeTasks::default();
    assert_eq!(
        tasks
            .call(
                call,
                &args,
                invocation(0),
                &mut None,
                &mut None,
                services(&source, &mut records, &alive)
            )
            .unwrap(),
        Some(CallResult::Pending(1))
    );
    assert!(source.updates.borrow().is_empty());
    assert!(
        !tasks
            .poll(
                1,
                &args,
                invocation(1),
                &mut None,
                &mut None,
                services(&source, &mut records, &alive)
            )
            .unwrap()
    );
    assert_eq!(*source.updates.borrow(), [(5, [256, 0, -512], -7, false)]);
    assert_eq!(
        source.lookups.get(),
        2,
        "the lookup is not repeated once started"
    );
    assert!(!records.waiting(), "no dialogue line is created");
    // The clip finishing ends the task; the next run does not look it up again.
    source.playing.set(false);
    assert!(
        tasks
            .poll(
                1,
                &args,
                invocation(2),
                &mut None,
                &mut None,
                services(&source, &mut records, &alive)
            )
            .unwrap()
    );
    assert_eq!(source.lookups.get(), 2);

    // A killed receiver is passed through and ends the task.
    let source = Source {
        sample: Cell::new(Some(5)),
        playing: Cell::new(true),
        ..Default::default()
    };
    let mut tasks = NativeTasks::default();
    tasks
        .call(
            call,
            &args,
            invocation(0),
            &mut None,
            &mut None,
            services(&source, &mut records, &alive),
        )
        .unwrap();
    assert!(
        tasks
            .poll(
                1,
                &args,
                invocation(1),
                &mut None,
                &mut None,
                services(&source, &mut records, &dead)
            )
            .unwrap()
    );
    assert!(source.updates.borrow().last().unwrap().3);

    // A text-only entry has no clip: the task completes on its next poll and never updates a channel.
    let source = Source::default();
    let mut tasks = NativeTasks::default();
    assert_eq!(
        tasks
            .call(
                call,
                &args,
                invocation(0),
                &mut None,
                &mut None,
                services(&source, &mut records, &alive)
            )
            .unwrap(),
        Some(CallResult::Pending(1))
    );
    assert!(
        tasks
            .poll(
                1,
                &args,
                invocation(1),
                &mut None,
                &mut None,
                services(&source, &mut records, &alive)
            )
            .unwrap()
    );
    assert!(source.updates.borrow().is_empty());
}
