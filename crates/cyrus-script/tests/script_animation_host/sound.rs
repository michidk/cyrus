//! Sound contracts.
use super::*;

#[test]
fn ambient_slots_retain_separate_handles_reset_explicitly_and_cancel_without_playback() {
    use cyrus_script::script::{EngineSwitches, ScriptClock, ScriptInputs};
    use cyrus_world::sound::{AmbientSoundDriver, AmbientSoundRequest, AmbientSoundUpdate};
    use std::sync::Mutex;
    #[derive(Debug, Default)]
    struct Driver(Mutex<Vec<AmbientSoundRequest>>);
    impl AmbientSoundDriver for Driver {
        fn update(&self, request: AmbientSoundRequest) -> Result<AmbientSoundUpdate, String> {
            self.0.lock().unwrap().push(request);
            Ok(AmbientSoundUpdate {
                channel: Some(if request.effect == 1 { 4 } else { 7 }),
                active: true,
            })
        }
    }
    let ambient = |effect| Operation::Call {
        call: Call {
            function_id: 3,
            kind: CallKind::Multitask,
            target: Object::Me,
            function: Native::AmbientSound,
            arguments: vec![
                Value::Integer { value: effect },
                Value::Integer { value: -40 },
                Value::Integer { value: 2000 },
            ],
        },
    };
    let mut data = scripts(vec![
        ambient(1),
        ambient(2),
        call(2, CallKind::Task, Object::Me),
        Operation::TaskStop { label: 0 },
        flag(),
        Operation::End { target: 5 },
    ]);
    data.definition.functions.push(Function {
        name: Native::AmbientSound,
        param_count: 3,
        kind: CallKind::Multitask,
    });
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 18).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    let driver = Driver::default();
    let inputs = ScriptInputs {
        services: cyrus_script::script::ScriptServices {
            ambient_sound: Some(&driver),
            ..Default::default()
        },
        switches: EngineSwitches {
            sound_reset: Some(false),
            ..Default::default()
        },
        clock: ScriptClock::nominal(0),
        ..Default::default()
    };
    world
        .advance(id, ScriptStage::Body(Thread::Main), inputs, None, None, 30)
        .unwrap();
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 3);
    world
        .advance(id, ScriptStage::Tasks, inputs, None, None, 30)
        .unwrap();
    let requests = driver.0.lock().unwrap().clone();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.channel)
            .collect::<Vec<_>>(),
        [None, None, Some(4), Some(7)]
    );
    assert!(requests.iter().all(|request| request.generation == 18
        && request.actor_index == 0
        && request.volume == -40
        && request.rate_offset_hz == 2000
        && !request.object_update_excluded));
    // At a high frame rate (scale 50, about 60 fps) the early runs' elapsed input reads zero;
    // the remembered slots stay, so the loops are updated instead of started again.
    world
        .advance(
            id,
            ScriptStage::Tasks,
            ScriptInputs {
                clock: ScriptClock {
                    frame_scale: Some(50),
                    ..inputs.clock
                },
                ..inputs
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(
        driver.0.lock().unwrap()[4..]
            .iter()
            .map(|request| request.channel)
            .collect::<Vec<_>>(),
        [Some(4), Some(7)]
    );
    world
        .advance(id, ScriptStage::Body(Thread::Main), inputs, None, None, 30)
        .unwrap();
    assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
    assert_eq!(
        driver.0.lock().unwrap().len(),
        6,
        "TaskStop issues no playback update"
    );
    world
        .advance(
            id,
            ScriptStage::Tasks,
            ScriptInputs {
                switches: EngineSwitches {
                    sound_reset: Some(true),
                    ..inputs.switches
                },
                ..inputs
            },
            None,
            None,
            30,
        )
        .unwrap();
    let requests = driver.0.lock().unwrap();
    assert_eq!(requests.len(), 7);
    assert_eq!((requests[6].effect, requests[6].channel), (2, None));
}

#[test]
fn routed_sound_commands_keep_receiver_and_authored_operands() {
    let definitions = [
        (Native::FlatSound, vec![12, -4, -10000]),
        (Native::EndMySound, vec![12]),
        (Native::EndSound, vec![12]),
        (Native::EndMySounds, vec![]),
        (Native::StopAllSounds, vec![]),
    ];
    let mut data = scripts(vec![Operation::End { target: 0 }]);
    let mut operations = Vec::new();
    data.definition.flags = (0..definitions.len())
        .map(|index| Flag {
            name: format!("Result{index}"),
            flag_type: "NUMBER".into(),
            initial_value: 99,
        })
        .collect();
    for (index, (name, values)) in definitions.iter().enumerate() {
        let function_id = data.definition.functions.len() as u16;
        data.definition.functions.push(Function {
            name: *name,
            param_count: values.len() as u8,
            kind: CallKind::Function,
        });
        let call = Call {
            function_id,
            kind: CallKind::Function,
            target: Object::Named { string: 0 },
            function: *name,
            arguments: values
                .iter()
                .map(|value| Value::Integer { value: *value })
                .collect(),
        };
        operations.push(if *name == Native::StopAllSounds {
            Operation::ObjectCall { call }
        } else {
            Operation::Assign {
                destination: Place::Flag {
                    index: index as u16,
                },
                formula: Formula {
                    first: Value::ObjectCall {
                        call: Box::new(call),
                    },
                    rest: vec![],
                },
            }
        });
    }
    operations.push(Operation::End { target: 0 });
    data.actors.get_mut("ACTOR").unwrap().program.steps = operations
        .into_iter()
        .enumerate()
        .map(|(index, operation)| {
            (
                index as u32,
                Step {
                    next: index as u32 + 1,
                    operation,
                },
            )
        })
        .collect();
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 18).unwrap();
    let caller = world.id(0).unwrap();
    let receiver = world.id(1).unwrap();
    let mut events = Vec::new();
    world
        .advance(
            caller,
            ScriptStage::Body(Thread::Main),
            Default::default(),
            Some(&mut |id, sound| {
                events.push((id, sound));
                Ok(())
            }),
            None,
            100,
        )
        .unwrap();
    assert_eq!(world.flags(), [0, 0, 0, 0, 99]);
    assert_eq!(
        events,
        vec![
            (
                receiver,
                ScriptSound::Flat {
                    effect: 12,
                    volume: -4,
                    rate_offset_hz: -10000
                }
            ),
            (
                receiver,
                ScriptSound::StopEffect {
                    effect: 12,
                    owned: true
                }
            ),
            (
                receiver,
                ScriptSound::StopEffect {
                    effect: 12,
                    owned: false
                }
            ),
            (receiver, ScriptSound::StopOwned),
            (receiver, ScriptSound::StopAll),
        ]
    );
}

#[test]
fn stop_all_sounds_numeric_consumption_fails_after_one_effect() {
    for target in [Object::Me, Object::Named { string: 0 }] {
        let call = Call {
            function_id: 3,
            kind: CallKind::Function,
            target: target.clone(),
            function: Native::StopAllSounds,
            arguments: vec![],
        };
        let mut data = scripts(vec![
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: if target == Object::Me {
                        Value::Call {
                            call: Box::new(call),
                        }
                    } else {
                        Value::ObjectCall {
                            call: Box::new(call),
                        }
                    },
                    rest: vec![],
                },
            },
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: Native::StopAllSounds,
            param_count: 0,
            kind: CallKind::Function,
        });
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 18).unwrap();
        let caller = world.id(0).unwrap();
        let receiver = if target == Object::Me {
            caller
        } else {
            world.id(1).unwrap()
        };
        let initial = world.flags().to_vec();
        let mut events = Vec::new();
        for attempt in 0..2 {
            let outcome = world.advance(
                caller,
                ScriptStage::Body(Thread::Main),
                Default::default(),
                Some(&mut |id, sound| {
                    events.push((id, sound));
                    Ok(())
                }),
                None,
                100,
            );
            assert!(
                outcome.is_err(),
                "target={target:?}, attempt={attempt}, events={events:?}, flags={:?}",
                world.flags()
            );
            let error = outcome.unwrap_err().to_string();
            assert!(error.contains("has no supported numeric result"), "{error}");
            assert_eq!(world.flags(), initial);
        }
        assert_eq!(events, [(receiver, ScriptSound::StopAll)]);
    }
}

#[test]
fn positional_sound_uses_live_slave_attribute_instead_of_retained_family_membership() {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Function,
                target: Object::Me,
                function: Native::Sound,
                arguments: vec![
                    Value::Integer { value: 1 },
                    Value::Integer { value: 0 },
                    Value::Integer { value: 0 },
                ],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::Sound,
        param_count: 3,
        kind: CallKind::Function,
    });
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::Slave] = 1;
    data.actors.get_mut("OTHER").unwrap().attributes[Attribute::Master] = 1;
    data.instances[0].map_position = [110, 0, 0];
    data.instances[1].map_position = [100, 0, 0];
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    world.refresh_families().unwrap();
    let id = world.id(0).unwrap();
    assert!(world.spatial(id).unwrap().parent.is_some());
    for slave in [1, 0, 1] {
        world
            .set_actor_attribute(id.index, Attribute::Slave as usize, slave)
            .unwrap();
        let expected = if slave != 0 {
            world.spatial(id).unwrap().effective.unwrap().position
        } else {
            world.spatial(id).unwrap().local.position
        };
        let mut events = Vec::new();
        world
            .advance(
                id,
                BODY,
                cyrus_script::script::ScriptInputs {
                    clock: cyrus_script::script::ScriptClock::nominal(0),
                    ..Default::default()
                },
                Some(&mut |_, sound| {
                    events.push(sound);
                    Ok(())
                }),
                None,
                20,
            )
            .unwrap();
        assert_eq!(
            events,
            [ScriptSound::Positional {
                effect: 1,
                volume: 0,
                rate_offset_hz: 0,
                position: expected,
                start_index: None
            }],
            "slave={slave}"
        );
    }
}

#[test]
fn speech_animation_owns_pending_prompt_and_override_at_its_cycle_boundary() {
    use cyrus_script::script::{
        DialogueLine, DialogueSource, EngineSwitches, PlayerInputs, PlayerQuery, QueryInputs,
        ScriptClock, ScriptInputs,
    };
    #[derive(Debug)]
    struct Source;
    impl DialogueSource for Source {
        fn update_ambient_rtx(&self, _: u8, _: [i32; 3], _: i32, _: bool) -> anyhow::Result<bool> {
            Ok(false)
        }
        fn stop_sample(&self, _: u8) -> anyhow::Result<()> {
            Ok(())
        }
        fn player_line(
            &self,
            _: [u8; 4],
            _: ScriptActorId,
            _: u32,
        ) -> anyhow::Result<std::task::Poll<Option<DialogueLine>>> {
            Ok(std::task::Poll::Ready(Some(DialogueLine {
                text: "spoken".into(),
                sample: Some(2),
                lifetime: 100,
            })))
        }
    }
    for native in [Native::RtxAnim, Native::RTXpAnim] {
        for (reset, distance) in [(false, 0), (true, 0), (false, 1601)] {
            let mut data = lockout_data(1, false);
            data.definition.functions.push(Function {
                name: native,
                param_count: 4,
                kind: CallKind::Task,
            });
            let operations = [
                Operation::Call {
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
                Operation::End { target: 0 },
                Operation::Call {
                    call: Call {
                        function_id: 5,
                        function: native,
                        kind: CallKind::Task,
                        target: Object::Me,
                        arguments: [
                            i32::from_le_bytes(*b"TEST"),
                            i32::from(AnimationGroup::TURN_LEFT),
                            i32::from(AnimationGroup::TURN_LEFT),
                            i32::from(AnimationGroup::TURN_LEFT),
                        ]
                        .map(|value| Value::Integer { value })
                        .to_vec(),
                    },
                },
                Operation::End { target: 2 },
            ];
            let actor = data.actors.get_mut("ACTOR").unwrap();
            actor.program.entry = 2;
            actor.program.steps = operations
                .into_iter()
                .enumerate()
                .map(|(i, operation)| {
                    (
                        i as u32,
                        Step {
                            next: i as u32 + 1,
                            operation,
                        },
                    )
                })
                .collect();
            data.content_id = data.content_identity().unwrap();
            let animations = Animations {
                version: 2,
                world: data.world,
                sections: Default::default(),
                models: Default::default(),
                unsupported: Default::default(),
                metadata: json!({"script_content_id": data.content_id, "actors":
                    (["ACTOR", "CYRUS"].map(|name| json!({"script_name":name,"animation_groups":
                        ([AnimationGroup::PANIC, AnimationGroup::TURN_LEFT].map(|group|
                            json!({"group_index":i32::from(group),"anim_type":0,"anim_id":1,
                                "commands":[{"opcode":0,"frame_reference":0},{"opcode":1}]})))})))}),
            };
            let mut world = ScriptWorld::prepare(&data, 7).unwrap();
            world.prepare_spatial().unwrap();
            let id = world.id(0).unwrap();
            let player = world.selected_player().unwrap();
            world
                .initialize_player_spatial(player, [0; 3], [0; 3])
                .unwrap();
            for actor in [id, player] {
                world
                    .bind_animation(actor, &animations, AnimationGroup::PANIC)
                    .unwrap();
            }
            let (_, mut activation) = activation_world(Native::Activate);
            activation.player = player;
            activation
                .actors
                .insert(player.index, activation.actors[&2]);
            activation.use_held = false;
            let activate = |world: &mut ScriptWorld| {
                world
                    .advance(
                        id,
                        ScriptStage::Body(Thread::Interrupt),
                        ScriptInputs {
                            activation: Some(&activation),
                            clock: ScriptClock::nominal(0),
                            ..Default::default()
                        },
                        None,
                        None,
                        30,
                    )
                    .unwrap();
            };
            activate(&mut world);
            // Selecting an item establishes an override while retaining pending text.
            world.activation_overlay(&activation, 0, true, 24).unwrap();
            activate(&mut world);
            assert_eq!(world.activation().prompt(), Some("Open"));
            assert_eq!(world.inspect(0, 0)["activation"]["prompt_override"], 24);
            let before = world.inspect(0, 0)["activation"].clone();
            let inputs = ScriptInputs {
                services: cyrus_script::script::ScriptServices {
                    dialogue_source: Some(&Source),
                    ..Default::default()
                },
                switches: EngineSwitches {
                    sound_reset: Some(reset),
                    ..Default::default()
                },
                clock: ScriptClock::nominal(1),
                player: PlayerInputs {
                    player_query: Some(QueryInputs {
                        player: Some(PlayerQuery {
                            position: [distance * 256, 0, 0],
                            heading: 0,
                        }),
                        distance_override: Some(false),
                        fallback_position: None,
                        linked_position: None,
                    }),
                    ..Default::default()
                },
                ..Default::default()
            };
            world.advance(id, BODY, inputs, None, None, 30).unwrap();
            let running = !reset && distance == 0;
            let clears = running && native == Native::RtxAnim;
            assert_eq!(
                world.activation().prompt(),
                if clears { None } else { Some("Open") },
                "{native:?}, reset={reset}, distance={distance}"
            );
            let after = world.inspect(0, 0)["activation"].clone();
            for field in ["owner", "holdoff", "prompt_override"] {
                assert_eq!(after[field], before[field]);
            }
            if !running {
                continue;
            }
            // Refill text while speech runs: polling, not only initial admission, clears it.
            activate(&mut world);
            world.advance(id, TASKS, inputs, None, None, 30).unwrap();
            assert_eq!(
                world.activation().prompt(),
                if clears { None } else { Some("Open") }
            );
            world
                .globals_mut()
                .dialogue_mut()
                .unwrap()
                .clear_line(Some(1));
            // The speaking group has finished; completion waits for leaving that group.
            for actor in [id, player] {
                world
                    .advance(actor, ScriptStage::Animation, inputs, None, None, 30)
                    .unwrap();
            }
            activate(&mut world);
            world.advance(id, TASKS, inputs, None, None, 30).unwrap();
            assert_eq!(
                world.actors()[0].runtime().unwrap().active_tasks(),
                0,
                "{native:?}: {}",
                world.inspect(0, 8)
            );
            assert_eq!(
                world.activation().prompt(),
                Some("Open"),
                "completion preserves pending text"
            );
            assert_eq!(
                world.inspect(0, 0)["activation"]["prompt_override"],
                if native == Native::RtxAnim { 0 } else { 24 }
            );
        }
    }
}
