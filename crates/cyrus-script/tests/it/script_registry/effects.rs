use super::*;
use cyrus_assets::effects::{EffectImage, Effects};
use cyrus_assets::script::PlacementType;
use cyrus_assets::surface::Surface;
use cyrus_game::random::EngineRandom;
use cyrus_script::{
    clock::ClockStep,
    script::{
        ActorEvent, EngineSwitches, ScriptActorSource, ScriptClock, ScriptHud, ScriptInputs,
        ScriptSound, ScriptStage, WorldSnapshotSources, camera::CameraPose,
    },
};
use cyrus_soup::Native;

fn source(capacity: u32, disabled: bool) -> Effects {
    Effects {
        ambient_brightness: Some(128),
        capacity,
        disabled,
        images: BTreeMap::from([(
            0x2500,
            EffectImage {
                name: "synthetic-death".into(),
                size: [1, 4],
                texture_scale: 256,
                delay_ms: 71,
                flags: 1,
                alpha: 151,
                frames: vec![vec![255; 16]; 4],
            },
        )]),
    }
}

#[test]
fn prepared_source_identity_preserves_legacy_bytes_and_validates_effect_variants() {
    let (scripts, _, animations, scene) = player_walking_fixture_with(|_| {});
    let effects = source(4, false);
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: Some(&effects),
        player: None,
        scripts: &scripts,
        animations: &animations,
        collision: &scene.collision,
    };
    let prefix = sources.prepare_identity().unwrap();
    let legacy =
        serde_json::to_vec(&(&scripts, &animations, &scene.collision, None::<&str>)).unwrap();
    let mut digest = blake3::Hasher::new();
    digest.update(&legacy);
    let without_effects = digest.finalize().to_hex().to_string();
    digest.update(&serde_json::to_vec(&effects).unwrap());
    let with_effects = digest.finalize().to_hex().to_string();
    assert_eq!(prefix.with_effects(None).unwrap(), without_effects);
    assert_eq!(prefix.with_effects(Some(&effects)).unwrap(), with_effects);
    assert_eq!(sources.identity().unwrap(), with_effects);
    assert_ne!(without_effects, with_effects);
    let mut changed = effects.clone();
    changed.capacity += 1;
    assert_ne!(prefix.with_effects(Some(&changed)).unwrap(), with_effects);
    changed.images.get_mut(&0x2500).unwrap().frames[0].pop();
    assert!(prefix.with_effects(Some(&changed)).is_err());
    let mut invalid_scripts = scripts.clone();
    invalid_scripts.content_id.clear();
    let invalid = WorldSnapshotSources {
        scripts: &invalid_scripts,
        identity_memo: Some(with_effects),
        ..sources
    };
    assert!(invalid.prepare_identity().is_err());
    assert_eq!(prefix.with_effects(None).unwrap(), without_effects);
}

#[test]
fn routed_fatal_health_emits_retained_effects_and_roundtrips_live_slots() {
    for (capacity, disabled) in [(2, false), (1, false), (0, false), (2, true)] {
        let (scripts, mut world, mut data, scene) = player_walking_fixture_with(|scripts| {
            for (attribute, value) in [(Attribute::Health, 40), (Attribute::PlayerType, 1)] {
                scripts.actors.get_mut("CYRUS").unwrap().attributes[attribute] = value;
            }
            let function_id = scripts.definition.functions.len() as u16;
            scripts.definition.functions.push(Function {
                name: Native::SetHealth,
                param_count: 1,
                kind: CallKind::Function,
            });
            scripts
                .actors
                .get_mut("LOGIC")
                .unwrap()
                .program
                .steps
                .get_mut(&0)
                .unwrap()
                .operation = Operation::ObjectCall {
                call: Call {
                    function_id,
                    function: Native::SetHealth,
                    kind: CallKind::Function,
                    target: Object::Player,
                    arguments: vec![Value::Integer { value: 0 }],
                },
            };
        });
        data.metadata["markers"] = serde_json::json!([]);
        data.metadata["walk_node_maps"] = serde_json::json!([]);
        let player = world
            .id(world
                .actors()
                .iter()
                .position(|actor| matches!(actor.source, ScriptActorSource::Player))
                .unwrap())
            .unwrap();
        world
            .advance(
                player,
                ScriptStage::Entry,
                ScriptInputs {
                    clock: ScriptClock::nominal(0),
                    ..Default::default()
                },
                None,
                None,
                100,
            )
            .unwrap();
        world.set_actor_surface(player, Surface::DEEPWATER).unwrap();
        world
            .initialize_camera_pose(CameraPose {
                position: [0; 3],
                angles: [0; 3],
            })
            .unwrap();
        let hud = ScriptHud::default();
        let mut random = EngineRandom::from_state(42);
        world
            .advance(
                world.id(0).unwrap(),
                ScriptStage::Body(Thread::Main),
                ScriptInputs {
                    hud: Some(&hud),
                    clock: ScriptClock::nominal(0),
                    switches: EngineSwitches {
                        death_suppressed: Some(false),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                None,
                Some(&mut random),
                100,
            )
            .unwrap();
        assert_eq!(
            world
                .globals()
                .selected_health()
                .unwrap()
                .death()
                .unwrap()
                .mode(),
            2
        );
        let prepared = world
            .prepare_ordinary_collision_query(
                player,
                &scene,
                &data,
                [10, 30],
                &[player, world.id(0).unwrap()],
            )
            .unwrap();
        let effects = source(capacity, disabled);
        world.prepare_environment_effects(&effects).unwrap();
        let mut sounds = Vec::new();
        for _ in 0..8 {
            world
                .advance_player_controller(
                    player,
                    cyrus_script::script::OrdinaryGroundQuery {
                        scene: &scene,
                        animations: &data,
                        prepared: &prepared,
                        distance: 4,
                        sidedness: false,
                    },
                    ClockStep {
                        nominal_ticks: 0,
                        frame_scale: 256,
                        fine_ticks: 0,
                    },
                    ScriptInputs {
                        hud: Some(&hud),
                        ..Default::default()
                    },
                    &mut random,
                    &mut |id, sound| {
                        assert_eq!(id, player);
                        sounds.push(sound);
                        Ok(())
                    },
                )
                .unwrap();
        }
        let active = world
            .environmental_effects()
            .unwrap()
            .active()
            .map(|(slot, effect)| (slot, effect.descriptor, effect.position, effect.frame))
            .collect::<Vec<_>>();
        if disabled || capacity == 0 {
            assert!(active.is_empty());
        } else {
            assert_eq!(active.len(), capacity as usize);
            assert_eq!(
                active,
                [(0, 0x2500, [8, 22, 23], 0), (1, 0x2500, [5, 22, 24], 0)][..capacity as usize]
            );
            let before = active.clone();
            world.prepare_environment_effects(&effects).unwrap();
            assert_eq!(
                world
                    .environmental_effects()
                    .unwrap()
                    .active()
                    .map(|(slot, effect)| (slot, effect.descriptor, effect.position, effect.frame))
                    .collect::<Vec<_>>(),
                before
            );
            let mut changed = effects.clone();
            changed.images.get_mut(&0x2500).unwrap().alpha = 152;
            assert!(world.prepare_environment_effects(&changed).is_err());
            let sources = WorldSnapshotSources {
                identity_memo: None,
                effects: Some(&effects),
                player: None,
                scripts: &scripts,
                animations: &data,
                collision: &scene.collision,
            };
            let missing = WorldSnapshotSources {
                identity_memo: None,
                effects: None,
                ..sources
            };
            let error = world.snapshot(&missing).err().unwrap();
            assert!(
                format!("{error:#}").contains("world effect snapshot source unavailable"),
                "{error:#}"
            );
            let saved = serde_json::to_value(world.snapshot(&sources).unwrap()).unwrap();
            let samples = BTreeMap::new();
            let context = || cyrus_script::script::WorldRestoreContext {
                generation: world.generation() + 1,
                globals: cyrus_script::script::GameplayGlobals::default(),
                samples: &samples,
            };
            for field in ["source", "slots", "descriptor", "frame", "active"] {
                let mut corrupt = saved.clone();
                match field {
                    "source" => corrupt["effects"]["source"] = "wrong-source".into(),
                    "slots" => {
                        corrupt["effects"]["slots"]
                            .as_array_mut()
                            .unwrap()
                            .push(serde_json::Value::Null);
                    }
                    "descriptor" => corrupt["effects"]["slots"][0]["descriptor"] = 1.into(),
                    "frame" => corrupt["effects"]["slots"][0]["frame"] = 4.into(),
                    "active" => corrupt["effects"]["slots"][0]["active"] = false.into(),
                    _ => unreachable!(),
                }
                assert!(
                    ScriptWorld::from_snapshot(
                        serde_json::from_value(corrupt).unwrap(),
                        &sources,
                        context()
                    )
                    .is_err(),
                    "accepted corrupt {field}"
                );
                assert_eq!(
                    serde_json::to_value(world.snapshot(&sources).unwrap()).unwrap(),
                    saved
                );
            }
            assert!(
                ScriptWorld::from_snapshot(
                    serde_json::from_value(saved.clone()).unwrap(),
                    &missing,
                    context()
                )
                .is_err()
            );
            let changed_sources = WorldSnapshotSources {
                identity_memo: None,
                effects: Some(&changed),
                ..sources
            };
            assert!(
                ScriptWorld::from_snapshot(
                    serde_json::from_value(saved.clone()).unwrap(),
                    &changed_sources,
                    context()
                )
                .is_err()
            );
            let mut restored = ScriptWorld::from_snapshot(
                serde_json::from_value(saved.clone()).unwrap(),
                &sources,
                context(),
            )
            .unwrap();
            assert_eq!(
                serde_json::to_value(restored.snapshot(&sources).unwrap()).unwrap()["effects"],
                saved["effects"]
            );
            if capacity == 2 {
                let mut draw_saved = saved.clone();
                draw_saved["effects"]["slots"][0]["descriptor"] = 0x22500.into();
                draw_saved["effects"]["slots"][0]["frame"] = 3.into();
                let mut drawing = ScriptWorld::from_snapshot(
                    serde_json::from_value(draw_saved).unwrap(),
                    &sources,
                    context(),
                )
                .unwrap();
                drawing.advance_environment_effects(1);
                assert_eq!(
                    drawing
                        .draw_environment_effects(7)
                        .map(|(slot, effect)| (slot, effect.position))
                        .collect::<Vec<_>>(),
                    [(1, [5, 22, 24])]
                );
                let captured = serde_json::to_value(drawing.snapshot(&sources).unwrap()).unwrap();
                assert_eq!(
                    captured["effects"]["slots"][0]["position"],
                    serde_json::json!([8, 13, 23])
                );
                let mut drawing = ScriptWorld::from_snapshot(
                    serde_json::from_value(captured).unwrap(),
                    &sources,
                    cyrus_script::script::WorldRestoreContext {
                        generation: drawing.generation() + 1,
                        ..context()
                    },
                )
                .unwrap();
                assert_eq!(drawing.draw_environment_effects(0).count(), 1);
                let captured = serde_json::to_value(drawing.snapshot(&sources).unwrap()).unwrap();
                assert_eq!(
                    captured["effects"]["slots"][0]["position"],
                    serde_json::json!([8, 11, 23])
                );
                drawing.advance_environment_effects(3);
                assert_eq!(drawing.draw_environment_effects(7).count(), 0);
                assert_eq!(
                    serde_json::to_value(drawing.snapshot(&sources).unwrap()).unwrap()["effects"]["slots"]
                        [0]["position"],
                    serde_json::json!([8, 11, 23])
                );
            }
            restored.advance_environment_effects(3);
            assert!(
                restored
                    .environmental_effects()
                    .unwrap()
                    .active()
                    .all(|(_, effect)| effect.frame == 3)
            );
            restored.advance_environment_effects(1);
            assert!(restored.environmental_effects().unwrap().is_empty());
            world.advance_environment_effects(3);
            assert!(
                world
                    .environmental_effects()
                    .unwrap()
                    .active()
                    .all(|(_, effect)| effect.frame == 3)
            );
            world.advance_environment_effects(1);
            assert!(world.environmental_effects().unwrap().is_empty());
        }
        assert_eq!(random.state(), 2681529084);
        assert_eq!(sounds.len(), 2);
        assert!(matches!(
            sounds[0],
            ScriptSound::Positional {
                rate_offset_hz: -28,
                ..
            }
        ));
        assert!(matches!(
            sounds[1],
            ScriptSound::Positional {
                rate_offset_hz: -12,
                ..
            }
        ));
        assert!(sounds.iter().all(|sound| matches!(
            sound,
            ScriptSound::Positional {
                effect: 71,
                volume: 0,
                position: [2560, -1536, 7680],
                ..
            }
        )));
    }
}

#[test]
fn actor_events_spawn_surface_effects_in_bit_order_and_shake_the_camera() {
    let (_scripts, mut world, data, scene) = player_walking_fixture_with(|_| {});
    let player = world
        .id(world
            .actors()
            .iter()
            .position(|actor| matches!(actor.source, ScriptActorSource::Player))
            .unwrap())
        .unwrap();
    world
        .advance(
            player,
            ScriptStage::Entry,
            ScriptInputs {
                clock: ScriptClock::nominal(0),
                ..Default::default()
            },
            None,
            None,
            100,
        )
        .unwrap();
    world
        .initialize_camera_pose(CameraPose {
            position: [0; 3],
            angles: [0; 3],
        })
        .unwrap();
    world
        .prepare_ordinary_collision_query(player, &scene, &data, [10, 30], &[player])
        .unwrap();
    let mut effects = source(8, false);
    let image = effects.images[&0x2500].clone();
    for descriptor in [0x2580, 0x2700] {
        effects.images.insert(descriptor, image.clone());
    }
    world.prepare_environment_effects(&effects).unwrap();
    let event = |flags, surface| ActorEvent {
        actor: player,
        flags,
        surface,
        position: Some([2560, 0, 5120]),
    };
    // A stored surface that no set bit names spawns nothing, and the shake bit needs no surface.
    world
        .apply_actor_events(&[event(0x0f, Some(Surface::UNKNOWN)), event(0x10, None)])
        .unwrap();
    assert!(world.environmental_effects().unwrap().is_empty());
    assert_eq!(world.camera().unwrap().shake, 32);
    // Water takes both of its bits, lava and sand one each, in emission order.
    world
        .apply_actor_events(&[
            event(6, Some(Surface::WATER)),
            event(1, Some(Surface::LAVA)),
            event(8, Some(Surface::SAND)),
        ])
        .unwrap();
    let active = world
        .environmental_effects()
        .unwrap()
        .active()
        .map(|(_, effect)| (effect.descriptor, effect.position[1]))
        .collect::<Vec<_>>();
    // The vertical point is the actor's extent plus 1536 Q8, less half the image height (512).
    let height = world
        .ordinary_collision_shape(player)
        .unwrap()
        .positive_extent[1];
    let y = height + 4;
    assert_eq!(active, [(0x2500, y), (0x2500, y), (0x2580, y), (0x2700, y)]);
    // A surface bit without a known stored surface fails instead of skipping.
    assert!(world.apply_actor_events(&[event(1, None)]).is_err());
}

#[test]
fn animation_stage_commits_actor_events_before_a_later_sound_failure() {
    use cyrus_world::animation::AnimationSound;
    let (mut world, mut data, models) = static_model_fixture({
        let mut scripts = cache();
        add_standalone_receivers(&mut scripts);
        scripts
    });
    let actor = world.id(0).unwrap();
    let definition = data.metadata["actors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|actor| actor["script_name"] == "LOGIC")
        .unwrap();
    definition["model_load_path"] = serde_json::json!("animation_table");
    definition["animation_groups"] = serde_json::json!([{
        "group_index":0,"anim_id":1,"anim_type":0,"commands":[
            {"opcode":0,"frame_reference":0},
            {"opcode":11,"value":22},
            {"opcode":4,"sound_param":9,"volume_shift":0},
            {"opcode":0,"frame_reference":1},{"opcode":1}
        ]
    }]);
    world
        .initialize_map_animation(actor, &data, 0, &mut |_, _| Ok(()))
        .unwrap();
    world.set_actor_surface(actor, Surface::WATER).unwrap();
    world
        .initialize_camera_pose(CameraPose {
            position: [0; 3],
            angles: [0; 3],
        })
        .unwrap();
    let scene = ordinary_collision_scene(world.world, models);
    world
        .prepare_ordinary_collision_query(actor, &scene, &data, [10, 30], &[actor])
        .unwrap();
    world
        .prepare_environment_effects(&source(4, false))
        .unwrap();
    world
        .advance(
            actor,
            ScriptStage::Animation,
            ScriptInputs {
                clock: ScriptClock::nominal(1),
                ..Default::default()
            },
            Some(&mut |_, _| panic!("initial frame selected before event commands")),
            None,
            100,
        )
        .unwrap();
    let mut emitted = Vec::new();
    let error = world
        .advance(
            actor,
            ScriptStage::Animation,
            ScriptInputs {
                clock: ScriptClock::nominal(1),
                ..Default::default()
            },
            Some(&mut |receiver, sound| {
                assert_eq!(receiver, actor);
                emitted.push(sound);
                anyhow::bail!("later sound failure witness")
            }),
            None,
            100,
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("later sound failure witness"));
    assert!(matches!(
        emitted.as_slice(),
        [ScriptSound::Animation {
            sound: AnimationSound::Play { effect: 9, .. },
            ..
        }]
    ));
    assert_eq!(world.camera().unwrap().shake, 32);
    let active = world
        .environmental_effects()
        .unwrap()
        .active()
        .map(|(_, effect)| effect.descriptor)
        .collect::<Vec<_>>();
    assert_eq!(active, [0x2500, 0x2500]);
    assert!(world.actors()[actor.index].failure().is_some());
}

#[test]
fn map_animation_initialization_keeps_a_shake_before_a_sound_failure() {
    use cyrus_world::animation::AnimationSound;
    let (mut world, mut data, _) = static_model_fixture({
        let mut scripts = cache();
        add_standalone_receivers(&mut scripts);
        scripts
    });
    let actor = world.id(0).unwrap();
    let definition = data.metadata["actors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|actor| actor["script_name"] == "LOGIC")
        .unwrap();
    definition["model_load_path"] = serde_json::json!("animation_table");
    definition["animation_groups"] = serde_json::json!([{
        "group_index":0,"anim_id":1,"anim_type":0,"commands":[
            {"opcode":11,"value":16},
            {"opcode":4,"sound_param":9,"volume_shift":0},
            {"opcode":0,"frame_reference":0},{"opcode":1}
        ]
    }]);
    world
        .initialize_camera_pose(CameraPose {
            position: [0; 3],
            angles: [0; 3],
        })
        .unwrap();
    let mut emitted = Vec::new();
    let error = world
        .initialize_map_animation(actor, &data, 0, &mut |_, sound| {
            emitted.push(sound);
            anyhow::bail!("initialization sound failure witness")
        })
        .unwrap_err();
    assert!(format!("{error:#}").contains("initialization sound failure witness"));
    assert!(matches!(
        emitted.as_slice(),
        [ScriptSound::Animation {
            sound: AnimationSound::Play { effect: 9, .. },
            ..
        }]
    ));
    assert_eq!(world.camera().unwrap().shake, 32);
    assert!(world.actors()[actor.index].failure().is_some());
}

#[test]
fn animation_events_without_matching_bits_need_no_external_sound_or_effect_services() {
    for flags in [0, 0x10000, 15] {
        let (mut world, mut data, _) = static_model_fixture({
            let mut scripts = cache();
            add_standalone_receivers(&mut scripts);
            scripts
        });
        let actor = world.id(0).unwrap();
        let definition = data.metadata["actors"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|actor| actor["script_name"] == "LOGIC")
            .unwrap();
        definition["model_load_path"] = serde_json::json!("animation_table");
        definition["animation_groups"] = serde_json::json!([{
            "group_index":0,"anim_id":1,"anim_type":0,"commands":[
                {"opcode":11,"value":flags},
                {"opcode":0,"frame_reference":0},
                {"opcode":11,"value":flags},
                {"opcode":0,"frame_reference":1},{"opcode":1}
            ]
        }]);
        world.set_actor_surface(actor, Surface::UNKNOWN).unwrap();
        world
            .initialize_map_animation(actor, &data, 0, &mut |_, _| {
                panic!("actor event reached audio adapter")
            })
            .unwrap();
        world
            .advance(
                actor,
                ScriptStage::Animation,
                ScriptInputs {
                    clock: ScriptClock::nominal(1),
                    ..Default::default()
                },
                None,
                None,
                100,
            )
            .unwrap();
        world
            .advance(
                actor,
                ScriptStage::Animation,
                ScriptInputs {
                    clock: ScriptClock::nominal(1),
                    ..Default::default()
                },
                None,
                None,
                100,
            )
            .unwrap();
        assert_eq!(world.animation_frame(actor).unwrap(), Some(1));
    }
}

#[test]
fn automatic_model_phase_keeps_initialization_events_when_later_admission_fails() {
    use bevy::prelude::*;
    use cyrus_assets::{
        animation::Animations,
        collision::{ModelVisibility, VisibilityNode},
    };
    use cyrus_script::script::{ScriptActors, ScriptStatus, ScriptView};
    use cyrus_world::animation::AnimationRequest;
    let mut scripts = cache();
    scripts.instances.truncate(1);
    add_standalone_receivers(&mut scripts);
    for placement in &mut scripts.instances {
        placement.object_type = PlacementType::MODEL;
        placement.map_position = [10, 20, 30];
    }
    scripts.content_id = scripts.content_identity().unwrap();
    let (mut world, mut data, _) = static_model_fixture(scripts.clone());
    data.metadata["markers"] = serde_json::json!([]);
    data.metadata["walk_node_maps"] = serde_json::json!([]);
    let definition = data.metadata["actors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|actor| actor["script_name"] == "LOGIC")
        .unwrap();
    definition["model_load_path"] = serde_json::json!("animation_table");
    definition["animation_groups"] = serde_json::json!([{
        "group_index":0,"anim_id":1,"anim_type":0,"commands":[
            {"opcode":11,"value":16},{"opcode":0,"frame_reference":0},{"opcode":1}
        ]
    }]);
    world
        .initialize_camera_pose(CameraPose {
            position: [0; 3],
            angles: [0; 3],
        })
        .unwrap();
    world
        .prepare_model_admission(
            &ModelVisibility {
                center: [0; 3],
                half_extent: 100,
                nodes: vec![VisibilityNode {
                    children: [None; 8],
                    objects: vec![60000],
                }],
            },
            1,
        )
        .unwrap();
    let (mut app, prepared, _) = revisit_test_app(&scripts);
    app.add_message::<cyrus_world::animation::AnimationTick>()
        .add_message::<cyrus_world::sound::SoundCue>();
    let source = prepared.animations.clone();
    app.world_mut()
        .resource_mut::<Assets<Animations>>()
        .insert(source.id(), data)
        .unwrap();
    app.insert_resource(prepared)
        .insert_resource(AnimationRequest(source.clone()))
        .insert_resource(ScriptView {
            source,
            position: [0; 3],
        });
    let _environment = bind_scheduler_environment(&mut app);
    app.update();
    app.world_mut().resource_mut::<ScriptActors>().current = Some(world);
    app.insert_resource(State::new(cyrus_game::AppState::InGame));
    app.update();
    app.update();
    let status = format!("{:?}", app.world().resource::<ScriptStatus>());
    assert!(
        status.contains("PVO selected object outside prepared tables"),
        "{status}"
    );
    let actors = app.world().resource::<ScriptActors>();
    let world = actors.current.as_ref().unwrap();
    assert_eq!(
        world.camera().unwrap().shake,
        32,
        "the later model-stage error must retain the earlier authored event"
    );
}

#[test]
fn selected_death_animation_events_allocate_before_the_death_controller_effect() {
    let (scripts, mut world, mut data, scene) = player_walking_fixture_with(|scripts| {
        for (attribute, value) in [(Attribute::Health, 40), (Attribute::PlayerType, 1)] {
            scripts.actors.get_mut("CYRUS").unwrap().attributes[attribute] = value;
        }
        let function_id = scripts.definition.functions.len() as u16;
        scripts.definition.functions.push(Function {
            name: Native::SetHealth,
            param_count: 1,
            kind: CallKind::Function,
        });
        scripts
            .actors
            .get_mut("LOGIC")
            .unwrap()
            .program
            .steps
            .get_mut(&0)
            .unwrap()
            .operation = Operation::ObjectCall {
            call: Call {
                function_id,
                function: Native::SetHealth,
                kind: CallKind::Function,
                target: Object::Player,
                arguments: vec![Value::Integer { value: 0 }],
            },
        };
    });
    let index = world
        .actors()
        .iter()
        .position(|actor| matches!(actor.source, ScriptActorSource::Player))
        .unwrap();
    data.metadata["actors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|actor| actor["script_name"] == "CYRUS")
        .unwrap()["animation_groups"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "group_index":134,"anim_id":1,"anim_type":0,"commands":[
                {"opcode":11,"value":1},{"opcode":0,"frame_reference":0},{"opcode":1}
            ]
        }));
    world = replace_health_test_animation(world, &scripts, &mut data, index, 0, |_| {});
    let player = world.id(index).unwrap();
    let timing = ScriptInputs {
        clock: ScriptClock::nominal(0),
        ..Default::default()
    };
    world
        .advance(player, ScriptStage::Entry, timing, None, None, 100)
        .unwrap();
    world.set_actor_surface(player, Surface::DEEPWATER).unwrap();
    world
        .initialize_camera_pose(CameraPose {
            position: [0; 3],
            angles: [0; 3],
        })
        .unwrap();
    let hud = ScriptHud::default();
    let mut random = EngineRandom::from_state(42);
    world
        .advance(
            world.id(0).unwrap(),
            ScriptStage::Body(Thread::Main),
            ScriptInputs {
                hud: Some(&hud),
                switches: EngineSwitches {
                    death_suppressed: Some(false),
                    ..timing.switches
                },
                ..timing
            },
            None,
            Some(&mut random),
            100,
        )
        .unwrap();
    assert_eq!(
        world
            .globals()
            .selected_health()
            .unwrap()
            .death()
            .unwrap()
            .mode(),
        2
    );
    // The retained death mode chooses its own effect; the current surface gates the
    // authored animation event independently.
    world.set_actor_surface(player, Surface::LAVA).unwrap();
    let prepared = world
        .prepare_ordinary_collision_query(player, &scene, &data, [10, 30], &[player])
        .unwrap();
    let mut effects = source(1, false);
    effects
        .images
        .insert(0x2580, effects.images[&0x2500].clone());
    world.prepare_environment_effects(&effects).unwrap();
    let mut sounds = Vec::new();
    for _ in 0..8 {
        world
            .advance_player_controller(
                player,
                cyrus_script::script::OrdinaryGroundQuery {
                    scene: &scene,
                    animations: &data,
                    prepared: &prepared,
                    distance: 4,
                    sidedness: false,
                },
                ClockStep {
                    nominal_ticks: 0,
                    frame_scale: 256,
                    fine_ticks: 0,
                },
                ScriptInputs {
                    hud: Some(&hud),
                    ..Default::default()
                },
                &mut random,
                &mut |_, sound| {
                    sounds.push(sound);
                    Ok(())
                },
            )
            .unwrap();
    }
    assert!(
        sounds
            .iter()
            .any(|sound| matches!(sound, ScriptSound::Positional { effect: 71, .. })),
        "death effect admission was not exercised"
    );
    let slots = world
        .environmental_effects()
        .unwrap()
        .active()
        .map(|(slot, effect)| (slot, effect.descriptor))
        .collect::<Vec<_>>();
    assert_eq!(
        slots,
        [(0, 0x2580)],
        "the authored event must allocate before the later death effect exhausts the shared pool"
    );
    assert!(!sounds.iter().any(|sound| matches!(
        sound,
        ScriptSound::Animation {
            sound: cyrus_world::animation::AnimationSound::Event { .. },
            ..
        }
    )));
}

#[test]
fn initialization_events_allocate_before_water_model_effects_in_the_shared_pool() {
    for capacity in [1, 2] {
        let (scripts, world, mut data, scene) = player_walking_fixture();
        let index = world
            .actors()
            .iter()
            .position(|actor| matches!(actor.source, ScriptActorSource::Player))
            .unwrap();
        data.metadata["actors"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|actor| actor["script_name"] == "CYRUS")
            .unwrap()["animation_groups"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "group_index":140,"anim_id":1,"anim_type":0,"commands":[
                    {"opcode":0,"frame_reference":0},{"opcode":2,"value":0}
                ]
            }));
        let mut world =
            replace_health_test_animation(world, &scripts, &mut data, index, 140, |saved| {
                saved["actors"][index]["model"]["current"] = serde_json::Value::Null;
                saved["actors"][index]["model"]["position"] =
                    serde_json::json!([10.0_f32.to_bits(), 75.0_f32.to_bits(), 30.0_f32.to_bits()]);
            });
        let player = world.id(index).unwrap();
        world
            .prepare_ordinary_collision_shape(player, &data, &scene)
            .unwrap();
        world
            .advance(
                player,
                ScriptStage::Animation,
                ScriptInputs {
                    clock: ScriptClock::nominal(0),
                    ..Default::default()
                },
                None,
                None,
                100,
            )
            .unwrap();
        world
            .prepare_model_admission(&Default::default(), scene.collision.placements.len())
            .unwrap();
        world.set_actor_surface(player, Surface::DEEPWATER).unwrap();
        world
            .initialize_camera_pose(CameraPose {
                position: [0; 3],
                angles: [0; 3],
            })
            .unwrap();
        let mut effects = source(capacity, false);
        effects
            .images
            .insert(0x2580, effects.images[&0x2500].clone());
        world.prepare_environment_effects(&effects).unwrap();
        let actor = world.id(0).unwrap();
        world
            .prepare_ordinary_collision_shape(actor, &data, &scene)
            .unwrap();
        world.set_actor_surface(actor, Surface::LAVA).unwrap();
        let definition = data.metadata["actors"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|actor| actor["script_name"] == "LOGIC")
            .unwrap();
        definition["model_load_path"] = serde_json::json!("animation_table");
        definition["raan_entries"] = serde_json::json!([{"file_path":"PLAYER.3D","frame_count":1}]);
        definition["animation_groups"] = serde_json::json!([{
            "group_index":0,"anim_id":1,"anim_type":0,"commands":[
                {"opcode":11,"value":1},{"opcode":0,"frame_reference":0},{"opcode":1}
            ]
        }]);
        world
            .initialize_map_animation(actor, &data, 0, &mut |_, _| {
                panic!("actor event reached audio adapter")
            })
            .unwrap();
        world.set_actor_surface(actor, Surface::UNKNOWN).unwrap();
        let hud = ScriptHud::default();
        world
            .refresh_automatic_models(
                &data,
                [0; 3],
                Some(&scene),
                ScriptInputs {
                    hud: Some(&hud),
                    ..Default::default()
                },
                Some(&mut EngineRandom::from_state(42)),
                &mut |_, _| Ok(()),
            )
            .unwrap();
        assert!(
            world.actors()[index].failure().is_none(),
            "{:?}",
            world.actors()[index].failure()
        );
        assert_eq!(
            world.model_position(player).unwrap(),
            Some([10.0, 58.0, 30.0])
        );
        let slots = world
            .environmental_effects()
            .unwrap()
            .active()
            .map(|(slot, effect)| (slot, effect.descriptor))
            .collect::<Vec<_>>();
        assert_eq!(slots, [(0, 0x2580), (1, 0x2500)][..capacity as usize]);
    }
}

/// A script whose actor calls `AddLightEffect(1, 2, 3, d, e, f, g, h)` and keeps the result in
/// its first local.
fn light_effect_scripts(arguments: [i32; 5]) -> Scripts {
    let mut scripts = cache();
    let function_id = scripts.definition.functions.len() as u16;
    scripts.definition.functions.push(Function {
        name: Native::AddLightEffect,
        param_count: 8,
        kind: CallKind::Function,
    });
    let [d, e, f, g, h] = arguments;
    scripts.actors.get_mut("LOGIC").unwrap().program.steps = BTreeMap::from([
        (
            0,
            Step {
                next: 1,
                operation: Operation::Assign {
                    destination: Place::Local { index: 0 },
                    formula: Formula {
                        first: Value::Call {
                            call: Box::new(Call {
                                function_id,
                                function: Native::AddLightEffect,
                                kind: CallKind::Function,
                                target: Object::Me,
                                arguments: [1, 2, 3, d, e, f, g, h]
                                    .map(|value| Value::Integer { value })
                                    .to_vec(),
                            }),
                        },
                        rest: vec![],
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
    ]);
    scripts.content_id = scripts.content_identity().unwrap();
    scripts
}

fn call_add_light_effect(world: &mut ScriptWorld) -> i32 {
    let id = world.id(0).unwrap();
    world
        .advance(
            id,
            ScriptStage::Body(Thread::Main),
            ScriptInputs {
                clock: ScriptClock::nominal(1),
                ..Default::default()
            },
            None,
            None,
            20,
        )
        .unwrap();
    world.actors()[0].runtime().unwrap().variables()[0]
        .integer()
        .unwrap()
}

#[test]
fn add_light_effect_runs_a_type_two_record_through_lifetime_modulation_and_submission() {
    let scripts = light_effect_scripts([100, 20, 7, 8, 10]);
    let mut world = ScriptWorld::prepare(&scripts, 17).unwrap();
    world
        .prepare_environment_effects(&source(2, false))
        .unwrap();
    // The record is allocated and returned; the position arguments do not place it.
    assert_eq!(call_add_light_effect(&mut world), 1);
    let record = *world
        .environmental_effects()
        .unwrap()
        .light_effects()
        .next()
        .unwrap();
    assert_eq!((record.position, record.lifetime), ([0; 3], 10));
    assert_eq!((record.radius.current, record.secondary.current), (100, 7));
    // It submits as a local light at the record's position with the descriptor's zero colour.
    let lights = world.object_lights();
    assert_eq!(
        lights
            .iter()
            .map(|light| (light.position, light.radius, light.rgb))
            .collect::<Vec<_>>(),
        [([0; 3], 100, [0; 3])]
    );
    // One update: the f/g channel draws first, then the d/e channel, each from the shared
    // generator as `start + Rnd(amplitude) - amplitude / 2`.
    let mut random = EngineRandom::from_state(42);
    let mut expected = EngineRandom::from_state(42);
    let secondary = 7 + expected.rnd(8).unwrap() - 4;
    let radius = 100 + expected.rnd(20).unwrap() - 10;
    world.advance_light_effects(1, &mut random).unwrap();
    let record = *world
        .environmental_effects()
        .unwrap()
        .light_effects()
        .next()
        .unwrap();
    assert_eq!(
        (
            record.secondary.current,
            record.radius.current,
            record.lifetime
        ),
        (secondary, radius, 9)
    );
    assert_eq!(random.state(), expected.state());
    // The record ends once the lifetime reaches zero, before its channels advance.
    let before = random.state();
    world.advance_light_effects(9, &mut random).unwrap();
    assert!(
        world
            .environmental_effects()
            .unwrap()
            .light_effects()
            .next()
            .is_none()
    );
    assert_eq!(random.state(), before, "an ended record draws nothing");
    assert!(world.object_lights().is_empty());
    // The freed slot is reused.
    assert_eq!(call_add_light_effect(&mut world), 1);
}

#[test]
fn add_light_effect_shares_the_pool_capacity_and_keeps_snapshots() {
    let scripts = light_effect_scripts([30, 0, 0, 0, 5]);
    let mut world = ScriptWorld::prepare(&scripts, 17).unwrap();
    world
        .prepare_environment_effects(&source(2, false))
        .unwrap();
    assert_eq!(call_add_light_effect(&mut world), 1);
    assert_eq!(call_add_light_effect(&mut world), 2);
    // A full pool returns zero instead of a record.
    assert_eq!(call_add_light_effect(&mut world), 0);
    // A disabled pool never allocates.
    let mut disabled = ScriptWorld::prepare(&scripts, 17).unwrap();
    disabled
        .prepare_environment_effects(&source(2, true))
        .unwrap();
    assert_eq!(call_add_light_effect(&mut disabled), 0);
    // The records survive a snapshot and restore.
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: scripts.world,
        metadata: serde_json::json!({"script_content_id": scripts.content_id,"actors":[]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let effects = source(2, false);
    let collision = Default::default();
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: Some(&effects),
        player: None,
        scripts: &scripts,
        animations: &data,
        collision: &collision,
    };
    let saved = world.snapshot(&sources).unwrap();
    let restored = ScriptWorld::from_snapshot(
        saved,
        &sources,
        cyrus_script::script::WorldRestoreContext {
            generation: world.generation() + 1,
            globals: Default::default(),
            samples: &BTreeMap::new(),
        },
    )
    .unwrap();
    assert_eq!(
        restored
            .environmental_effects()
            .unwrap()
            .light_effects()
            .copied()
            .collect::<Vec<_>>(),
        world
            .environmental_effects()
            .unwrap()
            .light_effects()
            .copied()
            .collect::<Vec<_>>()
    );
    assert_eq!(restored.object_lights().len(), 2);
}

/// One step per query, assigning `native(name)` to the query's local, then the end of the script.
fn query_steps(queries: &[(Native, &str)], first_function: u16) -> BTreeMap<u32, Step> {
    let mut steps: Vec<Operation> = queries
        .iter()
        .enumerate()
        .map(|(index, (native, _))| Operation::Assign {
            destination: Place::Local { index: index as u8 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: first_function + u16::from(*native == Native::FindAiShell),
                        function: *native,
                        kind: CallKind::Function,
                        target: Object::Me,
                        arguments: vec![Value::String {
                            index: index as u32,
                        }],
                    }),
                },
                rest: vec![],
            },
        })
        .collect();
    steps.push(Operation::End { target: 0 });
    steps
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
        .collect()
}

/// Runs `queries` (`CountAiShells` or `FindAiShell` over a name) as one script on actor 0 after
/// starting the named shells in order, and returns the locals the results landed in.
fn shell_list_world(shells: &[&str], queries: &[(Native, &str)]) -> anyhow::Result<Vec<i32>> {
    let mut scripts = cache();
    let first_function = scripts.definition.functions.len() as u16;
    for native in [Native::CountAiShells, Native::FindAiShell] {
        scripts.definition.functions.push(Function {
            name: native,
            param_count: 1,
            kind: CallKind::Function,
        });
    }
    for name in shells
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
    {
        let mut shell = scripts.actors["LOGIC"].clone();
        shell.code_origin += 1000 + 100 * scripts.actors.len() as u32;
        shell.header_index += 100 + scripts.actors.len();
        scripts.actors.insert(name.into(), shell);
    }
    let logic = scripts.actors.get_mut("LOGIC").unwrap();
    logic.program.strings = queries.iter().map(|(_, name)| (*name).into()).collect();
    logic.program.variables = vec![0; 8];
    logic.instance_variables = vec![vec![0; 8]; logic.instance_variables.len()];
    logic.program.steps = query_steps(queries, first_function);
    scripts.content_id = scripts.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 17).unwrap();
    for shell in shells {
        world.spawn_shell(shell)?;
    }
    let id = world.id(0)?;
    world.advance(
        id,
        ScriptStage::OrdinaryMain,
        ScriptInputs {
            clock: ScriptClock::nominal(1),
            ..Default::default()
        },
        None,
        None,
        100,
    )?;
    world.actors()[0]
        .runtime()
        .unwrap()
        .variables()
        .iter()
        .take(queries.len())
        .map(|value| value.integer())
        .collect()
}

#[test]
fn count_and_find_ai_shells_walk_the_running_shell_list_by_filename_stem() {
    let results = shell_list_world(
        &["ALPHA", "BETA", "ALPHA"],
        &[
            (Native::CountAiShells, "alpha"),
            (Native::CountAiShells, "system\\Alpha.dat"),
            (Native::CountAiShells, "beta"),
            (Native::CountAiShells, "gamma"),
            (Native::FindAiShell, "ALPHA"),
            (Native::FindAiShell, "gamma"),
        ],
    )
    .unwrap();
    // Duplicates all count; the directory and extension are not part of the stem; presence is
    // a flag, not a count.
    assert_eq!(results, [2, 2, 1, 0, 1, 0]);
    // With no shell running the list head is null.
    assert_eq!(
        shell_list_world(
            &[],
            &[
                (Native::CountAiShells, "alpha"),
                (Native::FindAiShell, "alpha")
            ]
        )
        .unwrap(),
        [0, 0]
    );
}

#[test]
fn an_eight_character_shell_name_depends_on_its_next_link() {
    // The nine-byte entry copy reads the low byte of the next link: the list tail (null link)
    // equals the query's terminator, any other entry depends on a heap address.
    assert_eq!(
        shell_list_world(&["EIGHTCHR"], &[(Native::CountAiShells, "eightchrx")]).unwrap(),
        [1]
    );
    let error = shell_list_world(
        &["EIGHTCHR", "EIGHTCHR"],
        &[(Native::CountAiShells, "eightchr")],
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("next link"), "{error:#}");
    // A shorter name never reaches the ninth byte.
    assert_eq!(
        shell_list_world(
            &["SEVENCH", "SEVENCH"],
            &[(Native::CountAiShells, "sevench")]
        )
        .unwrap(),
        [2]
    );
}

#[test]
fn test_task_through_the_scheduler_keeps_its_slot_while_the_player_is_near() {
    let (_, mut world, mut data, scene) = player_walking_fixture_with(|scripts| {
        let id = scripts.definition.functions.len() as u16;
        scripts.definition.functions.push(Function {
            name: Native::TestTask,
            param_count: 1,
            kind: CallKind::Task,
        });
        scripts.actors.get_mut("LOGIC").unwrap().program.steps = BTreeMap::from([
            (
                0,
                Step {
                    next: 1,
                    operation: wait(
                        id,
                        Native::TestTask,
                        CallKind::Task,
                        vec![Value::Integer { value: 0 }],
                    ),
                },
            ),
            (
                1,
                Step {
                    next: 2,
                    operation: Operation::End { target: 0 },
                },
            ),
        ]);
    });
    data.metadata["markers"] = serde_json::json!([]);
    data.metadata["walk_node_maps"] = serde_json::json!([]);
    let player = world.selected_player().unwrap();
    world.begin_player_movement_update(player, 0).unwrap();
    let before = world.spatial(world.id(0).unwrap()).unwrap().local.position;
    for round in 0..4 {
        scheduler_round_with(&mut world, &data, &scene, round, false, true)
            .unwrap_or_else(|error| panic!("round {round}: {error:#}"));
        // Within 131072 of the player the task asks for no movement and is never released.
        assert_eq!(world.actors()[0].runtime().unwrap().active_tasks(), 1);
    }
    assert_eq!(
        world.spatial(world.id(0).unwrap()).unwrap().local.position,
        before
    );
}
