//! Public native admission keeps retained actor owners independent and rejects atomically.
use super::*;

#[test]
fn original_created_records_keep_distinct_receivers_and_native_spatial_scheduling()
-> anyhow::Result<()> {
    use cyrus_script::script::{
        ScriptActorSource, ScriptClock, ScriptInputs, WorldRestoreContext, WorldSnapshotSources,
    };
    let mut scripts = cache();
    let function = scripts.definition.functions.len() as u16;
    scripts.definition.functions.push(Function {
        name: Native::SetPosition,
        param_count: 3,
        kind: CallKind::Function,
    });
    scripts
        .actors
        .get_mut("LOGIC")
        .unwrap()
        .program
        .steps
        .insert(
            1,
            Step {
                next: 2,
                operation: Operation::Call {
                    call: Call {
                        function_id: function,
                        function: Native::SetPosition,
                        kind: CallKind::Function,
                        target: Object::Me,
                        arguments: [1536 << 8, 0, 1024 << 8]
                            .map(|value| Value::Integer { value })
                            .to_vec(),
                    },
                },
            },
        );
    scripts.content_id = scripts.content_identity()?;
    let mut world = ScriptWorld::prepare(&scripts, 20)?;
    world.prepare_spatial()?;
    let creator = world.id(0)?;
    let created = [
        world.create_object(creator, "LOGIC", [0; 3], [0; 3])?,
        world.create_object(creator, "LOGIC", [0; 3], [0; 3])?,
    ];
    let ids = (0..world.actors().len())
        .map(|index| world.id(index))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let objects = ids
        .iter()
        .enumerate()
        .map(|(ordinal, id)| {
            let actor = &world.actors()[id.index];
            let mut object = synthetic_original_player([1024 << 8, ordinal as i32, 1024 << 8]);
            let runtime = actor.runtime_identifier.unwrap();
            object.object_id = if created.contains(id) {
                0
            } else {
                i32::from(runtime as u16)
            };
            object.body[20..22].copy_from_slice(&runtime.to_le_bytes());
            object.attributes = Some(*actor.attributes().bytes());
            if created.contains(id) {
                object.body[0x237] = 1;
            }
            object
        })
        .collect::<Vec<_>>();
    let bindings = ids.iter().copied().zip(&objects).collect::<Vec<_>>();
    world.restore_original_actor_states(&bindings)?;
    world.restore_original_actor_lists(&bindings)?;
    let order = ids.iter().rev().copied().collect::<Vec<_>>();
    assert_eq!(world.ordinary_actors([1024, 1024])?, order);
    for (ordinal, id) in ids.iter().enumerate() {
        assert_eq!(world.spatial(*id)?.local.position[1], ordinal as i32);
    }
    for id in created {
        let actor = &world.actors()[id.index];
        assert!(matches!(
            actor.source,
            ScriptActorSource::RestoredCreated(_)
        ));
        assert!(!actor.control_state().unwrap().object_update_excluded);
        assert!(actor.control_state().unwrap().creator.is_none());
    }
    let (_, _, animations) = revisit_test_app(&scripts);
    let collision = Default::default();
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: None,
        player: None,
        scripts: &scripts,
        animations: &animations,
        collision: &collision,
    };
    let before = serde_json::to_value(world.snapshot(&sources)?)?;
    world.update_created(
        ScriptInputs {
            clock: ScriptClock::nominal(1),
            ..Default::default()
        },
        &mut Default::default(),
        &mut |_, _| Ok(()),
        100,
    )?;
    assert_eq!(serde_json::to_value(world.snapshot(&sources)?)?, before);
    let samples = Default::default();
    for generation in [21, 22] {
        world = ScriptWorld::from_snapshot(
            world.snapshot(&sources)?,
            &sources,
            WorldRestoreContext {
                generation,
                globals: Default::default(),
                samples: &samples,
            },
        )?;
        assert_eq!(
            world
                .ordinary_actors([1024, 1024])?
                .iter()
                .map(|id| id.index)
                .collect::<Vec<_>>(),
            order.iter().map(|id| id.index).collect::<Vec<_>>()
        );
        assert!(matches!(
            world.actors()[created[0].index].source,
            ScriptActorSource::RestoredCreated(_)
        ));
    }
    let moving = world.id(created[1].index)?;
    let variable = world.actors()[moving.index].runtime().unwrap().variables()[0].integer()?;
    world.update_ordinary(
        &animations,
        [1024, 1024],
        cyrus_script::script::OrdinaryInputs {
            scripts: ScriptInputs {
                clock: ScriptClock::nominal(1),
                ..Default::default()
            },
            scene: None,
        },
        &mut Default::default(),
        &mut |_, _| Ok(()),
        100,
    )?;
    for actor in world.actors() {
        assert!(actor.failure().is_none(), "{:?}", actor.failure());
    }
    assert_eq!(
        world.actors()[moving.index].runtime().unwrap().variables()[0].integer()?,
        variable + 1
    );
    world.flush_map_updates([0; 3], false)?;
    let relocated = serde_json::to_value(world.snapshot(&sources)?)?;
    assert!(
        relocated["actor_lists"]["membership"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!([moving.index, [3, 2]]))
    );
    let mut killed = serde_json::to_value(world.snapshot(&sources)?)?;
    killed["actors"][created[0].index]["control"]["killed"] = true.into();
    world = ScriptWorld::from_snapshot(
        serde_json::from_value(killed)?,
        &sources,
        WorldRestoreContext {
            generation: 23,
            globals: Default::default(),
            samples: &samples,
        },
    )?;
    world.update_created(
        ScriptInputs {
            clock: ScriptClock::nominal(1),
            ..Default::default()
        },
        &mut Default::default(),
        &mut |_, _| Ok(()),
        100,
    )?;
    let survivors = world
        .ordinary_actors([1024, 1024])?
        .iter()
        .map(|id| id.index)
        .collect::<Vec<_>>();
    assert!(!survivors.contains(&created[0].index));
    assert!(survivors.contains(&created[1].index));
    world = ScriptWorld::from_snapshot(
        world.snapshot(&sources)?,
        &sources,
        WorldRestoreContext {
            generation: 24,
            globals: Default::default(),
            samples: &samples,
        },
    )?;
    assert_eq!(
        world
            .ordinary_actors([1024, 1024])?
            .iter()
            .map(|id| id.index)
            .collect::<Vec<_>>(),
        survivors
    );
    Ok(())
}

#[test]
fn imported_slave_without_family_parent_retains_saved_model_pose() -> anyhow::Result<()> {
    let (mut world, data, _) = static_model_fixture(cache());
    let actor = world.id(0)?;
    let identifier = world.actors()[actor.index].runtime_identifier.unwrap();
    let mut object = synthetic_original_player([100, 200, 300]);
    object.object_id = i32::from(identifier as u16);
    object.body[20..22].copy_from_slice(&identifier.to_le_bytes());
    let mut attributes = world.actors()[actor.index].attributes().clone();
    attributes[Attribute::Slave] = 1;
    object.attributes = Some(*attributes.bytes());
    let matrix = set_imported_quarter_turn(&mut object);
    object.body[0x39..0x3d].copy_from_slice(&12.5f32.to_le_bytes());
    object.body[0xd7..0xdb].copy_from_slice(&4096i32.to_le_bytes());
    world.restore_original_actor_states(&[(actor, &object)])?;
    assert!(world.spatial(actor)?.parent.is_none());
    for _ in 0..2 {
        world.refresh_families()?;
        world.refresh_model_presentations(&data, &[actor])?;
        let current = world.model_presentation(actor)?.unwrap();
        assert_eq!(current.position[0], 12.5);
        assert_eq!(current.pose.position[0], 4096);
        assert_eq!(current.pose.matrix, matrix);
        assert_eq!(world.spatial(actor)?.local.position, [100, 200, 300]);
    }
    Ok(())
}

#[test]
fn original_actor_state_preserves_histories_and_rejects_without_mutation() -> anyhow::Result<()> {
    let (scripts, mut world, data, mut scene) = player_walking_fixture();
    scene.source_identity = Some("synthetic-original-actor".into());
    let player = world.selected_player().unwrap();
    let mut object = synthetic_original_player([100, 200, 300]);
    object.body[20..22].copy_from_slice(
        &world.actors()[player.index]
            .runtime_identifier
            .unwrap()
            .to_le_bytes(),
    );
    for offset in [8, 12] {
        object.body[offset..offset + 4].copy_from_slice(&(-1i32).to_le_bytes());
    }
    for (offset, value) in [
        (0xfb, 91i32),
        (0xef, 71),
        (0x144, 83),
        (0x150, 57),
        (0x114, 61),
    ] {
        object.body[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for axis in 0..3 {
        object.body[0x51 + (axis * 3 + axis) * 4..0x55 + (axis * 3 + axis) * 4]
            .copy_from_slice(&1f32.to_bits().to_le_bytes());
    }
    object.body[0x39..0x3d].copy_from_slice(&12.5f32.to_bits().to_le_bytes());
    object.body[0x107] = 1;
    object.body[0x108..0x10c].copy_from_slice(&42i32.to_le_bytes());
    object.body[0x1cc] = 48;
    object.body[0x1fe] = 3;
    object.body[0x1ff] = 87;
    object.body[0x237] = 1;
    object.attributes = Some(*world.actors()[player.index].attributes().bytes());
    let sources = cyrus_script::script::WorldSnapshotSources {
        identity_memo: None,
        effects: None,
        player: Some(&scene),
        scripts: &scripts,
        animations: &data,
        collision: &scene.collision,
    };
    let before = serde_json::to_value(world.snapshot(&sources)?)?;
    let mut foreign = object.clone();
    foreign.body[20..22].copy_from_slice(&999u16.to_le_bytes());
    let mut missing_support = object.clone();
    missing_support.body[0x1d4..0x1d8].copy_from_slice(&999i32.to_le_bytes());

    let mut broken = object.clone();
    broken.body[0x51..0x55].copy_from_slice(&f32::NAN.to_bits().to_le_bytes());
    for bindings in [
        vec![(player, &broken)],
        vec![(player, &foreign)],
        vec![(player, &missing_support)],
        vec![(player, &object), (player, &object)],
    ] {
        assert!(world.restore_original_actor_states(&bindings).is_err());
        assert_eq!(serde_json::to_value(world.snapshot(&sources)?)?, before);
    }
    object.body[0x21..0x25].copy_from_slice(&1u32.to_le_bytes());
    let mut link = [0u8; 60];
    for (index, value) in [-1i32, 11, 12, 13, 21, 22, 23, 31, 32, 33]
        .into_iter()
        .enumerate()
    {
        link[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    object.opaque_60 = Some(link);
    world.restore_original_actor_states(&[(player, &object)])?;
    let spatial = world.spatial(player)?;
    assert_eq!(spatial.local.position, [100, 200, 300]);
    assert_eq!(spatial.previous_local_position, [91, 0, 0]);
    assert_eq!(spatial.angle_history, [57, 0, 0]);
    assert_eq!(spatial.initial_angles, [83, 0, 0]);
    assert_eq!(spatial.water_rollback_position, Some([61, 0, 0]));
    let control = world.actors()[player.index].control_state().unwrap();
    assert!(control.object_update_excluded);
    assert_eq!(control.move_counter, 48);
    assert_eq!(control.stable_local_position, [42, 0, 0]);
    assert_eq!((control.torch_burning, control.torch_saved), (3, 87));
    let snapshot = serde_json::to_value(world.snapshot(&sources)?)?;
    assert_eq!(
        snapshot["spatial"]["actors"][player.index]["link_cache"],
        serde_json::json!([21, 22, 23])
    );
    assert_eq!(
        snapshot["spatial"]["actors"][player.index]["link_previous"],
        serde_json::json!([31, 32, 33])
    );
    assert!(world.spatial(player)?.linked_position().is_none());
    assert_eq!(
        snapshot["actors"][player.index]["model"]["position"][0],
        12.5f32.to_bits()
    );
    assert!(world.retain_ordinary_water_position(player)?);
    assert_eq!(
        world.spatial(player)?.water_rollback_position,
        Some([100, 200, 300])
    );
    object.body[0x237] = 0;
    world.restore_original_actor_states(&[(player, &object)])?;
    assert!(
        !world.actors()[player.index]
            .control_state()
            .unwrap()
            .object_update_excluded
    );
    world.snapshot_spatial(player)?;
    assert_eq!(
        world.spatial(player)?.previous_local_position,
        [100, 200, 300]
    );
    assert_eq!(
        world.actors()[player.index]
            .control_state()
            .unwrap()
            .torch_saved,
        87
    );
    Ok(())
}

#[test]
fn imported_start_position_survives_native_snapshot_restoration() -> anyhow::Result<()> {
    use cyrus_script::script::{ScriptActorSource, WorldRestoreContext, WorldSnapshotSources};
    let mut scripts = cache();
    for placement in &mut scripts.instances {
        placement.object_type = PlacementType::MODEL;
        placement.map_position = [10, 20, 30];
    }
    scripts.content_id = scripts.content_identity()?;
    let (mut world, data, _) = static_model_fixture(scripts.clone());
    let collision = Default::default();
    let actor = world.id(0)?;
    let ScriptActorSource::Map(_) = &world.actors()[actor.index].source else {
        panic!("map fixture required")
    };
    let mut object = synthetic_original_player([100, 200, 300]);
    object.object_id = i32::from(world.actors()[actor.index].runtime_identifier.unwrap() as u16);
    object.body[20..22].copy_from_slice(
        &world.actors()[actor.index]
            .runtime_identifier
            .unwrap()
            .to_le_bytes(),
    );
    object.attributes = Some(*world.actors()[actor.index].attributes().bytes());
    for offset in [8, 12] {
        object.body[offset..offset + 4].copy_from_slice(&(-1i32).to_le_bytes());
    }
    object.body[0xef..0xf3].copy_from_slice(&777i32.to_le_bytes());
    world.restore_original_actor_states(&[(actor, &object)])?;
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: None,
        player: None,
        scripts: &scripts,
        animations: &data,
        collision: &collision,
    };
    let snapshot = world.snapshot(&sources)?;
    let mut restored = ScriptWorld::from_snapshot(
        snapshot,
        &sources,
        WorldRestoreContext {
            generation: 101,
            globals: Default::default(),
            samples: &BTreeMap::new(),
        },
    )?;
    let id = restored.id(actor.index)?;
    restored.snapshot_spatial(id)?;
    let snapshot = serde_json::to_value(restored.snapshot(&sources)?)?;
    assert_eq!(
        snapshot["spatial"]["actors"][actor.index]["locations"][0][0],
        777
    );
    Ok(())
}

#[test]
fn imported_local_matrix_refresh_is_independent_of_attached_angles() -> anyhow::Result<()> {
    use cyrus_script::script::{WorldRestoreContext, WorldSnapshotSources};
    let mut scripts = cache();
    for placement in &mut scripts.instances {
        placement.object_type = PlacementType::MODEL;
        placement.map_position = [10, 20, 30];
    }
    scripts.content_id = scripts.content_identity()?;
    let (mut world, data, _) = static_model_fixture(scripts.clone());
    let id = world.id(0)?;
    let mut object = synthetic_original_player([100, 200, 300]);
    let identifier = world.actors()[id.index].runtime_identifier.unwrap();
    object.object_id = i32::from(identifier as u16);
    object.body[20..22].copy_from_slice(&identifier.to_le_bytes());
    object.attributes = Some(*world.actors()[id.index].attributes().bytes());
    let matrix = set_imported_quarter_turn(&mut object);
    world.restore_original_actor_states(&[(id, &object)])?;
    assert_eq!(world.spatial(id)?.effective.unwrap().angles, [0; 3]);
    let collision = Default::default();
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: None,
        player: None,
        scripts: &scripts,
        animations: &data,
        collision: &collision,
    };
    // Both direct import and a native save made before the first refresh must
    // retain the local matrix baseline independently of the attached cache.
    let mut resumed = ScriptWorld::from_snapshot(
        world.snapshot(&sources)?,
        &sources,
        WorldRestoreContext {
            generation: 101,
            globals: Default::default(),
            samples: &BTreeMap::new(),
        },
    )?;
    for world in [&mut world, &mut resumed] {
        let id = world.id(0)?;
        world.snapshot_spatial(id)?;
        world.refresh_transform(id)?;
        assert_eq!(world.spatial(id)?.local.matrix, matrix);
        world.refresh_transform(id)?;
        assert_eq!(world.spatial(id)?.local.matrix, matrix);
        let mut turning = serde_json::to_value(world.snapshot(&sources)?)?;
        turning["spatial"]["actors"][0]["local"]["angles"][1] = 768.into();
        let mut turned = ScriptWorld::from_snapshot(
            serde_json::from_value(turning)?,
            &sources,
            WorldRestoreContext {
                generation: 102,
                globals: Default::default(),
                samples: &BTreeMap::new(),
            },
        )?;
        let id = turned.id(0)?;
        turned.refresh_transform(id)?;
        assert_eq!(
            turned.spatial(id)?.local.matrix.transform([0, 0, 256])?,
            [-181, 0, -181]
        );
        let matrix = turned.spatial(id)?.local.matrix;
        turned.refresh_transform(id)?;
        assert_eq!(turned.spatial(id)?.local.matrix, matrix);
    }
    Ok(())
}

fn set_imported_quarter_turn(
    object: &mut rgpre::import::savegame::SaveObject,
) -> cyrus_world::transform::Matrix {
    for offset in [8, 12] {
        object.body[offset..offset + 4].copy_from_slice(&(-1i32).to_le_bytes());
    }
    // Local and previous yaw name the stored matrix. The independent attached
    // angle fields retain their allocation zeros.
    for offset in [0x124, 0x154] {
        object.body[offset..offset + 4].copy_from_slice(&512i32.to_le_bytes());
    }
    let matrix = cyrus_world::transform::Matrix::orientation([0, 512, 0]);
    for (index, component) in matrix.0.into_iter().flatten().enumerate() {
        object.body[0x51 + index * 4..0x55 + index * 4]
            .copy_from_slice(&component.to_bits().to_le_bytes());
    }
    matrix
}

#[test]
fn original_actor_lists_reinsert_restored_cells_in_record_order() -> anyhow::Result<()> {
    let mut scripts = cache();
    // Authored placement order and cells deliberately disagree with the save.
    scripts.instances[0].map_position = [60000, 0, 60000];
    scripts.instances[1].map_position = [61000, 0, 61000];
    scripts.content_id = scripts.content_identity()?;
    let mut world = ScriptWorld::prepare(&scripts, 19)?;
    world.prepare_spatial()?;
    let ids = [world.id(0)?, world.id(1)?];
    let objects = ids.map(|id| {
        let mut object = synthetic_original_player([1024 << 8, 0, 1024 << 8]);
        for offset in [8, 12] {
            object.body[offset..offset + 4].copy_from_slice(&(-1i32).to_le_bytes());
        }
        let runtime = world.actors()[id.index].runtime_identifier.unwrap();
        object.object_id = i32::from(runtime as u16);
        object.body[20..22].copy_from_slice(&runtime.to_le_bytes());
        object.attributes = Some(*world.actors()[id.index].attributes().bytes());
        object
    });
    let bindings = [(ids[1], &objects[1]), (ids[0], &objects[0])];
    world.restore_original_actor_states(&bindings)?;
    // Populate an old cached selection before replacing the lists.
    world.ordinary_actors([60000, 60000])?;
    world.restore_original_actor_lists(&bindings)?;
    assert_eq!(world.ordinary_actors([1024, 1024])?, &ids);
    let before = world.ordinary_actors([1024, 1024])?.to_vec();
    for invalid in [vec![bindings[0]], vec![bindings[0], bindings[0]]] {
        assert!(world.restore_original_actor_lists(&invalid).is_err());
        assert_eq!(world.ordinary_actors([1024, 1024])?, before);
    }
    let mut wrong = objects[0].clone();
    wrong.body[20..22].copy_from_slice(&999u16.to_le_bytes());
    let mut excluded = objects[0].clone();
    excluded.body[0x237] = 1;
    for bad in [&wrong, &excluded] {
        assert!(
            world
                .restore_original_actor_lists(&[(ids[1], &objects[1]), (ids[0], bad)])
                .is_err()
        );
        assert_eq!(world.ordinary_actors([1024, 1024])?, before);
    }
    // A different restored cell changes row-major traversal, not save identity.
    let mut earlier = objects[1].clone();
    earlier.body[0xd3..0xd7].copy_from_slice(&(512i32 << 8).to_le_bytes());
    let reordered = [(ids[1], &earlier), (ids[0], &objects[0])];
    world.restore_original_actor_states(&reordered)?;
    world.restore_original_actor_lists(&reordered)?;
    assert_eq!(world.ordinary_actors([1024, 1024])?, &[ids[1], ids[0]]);
    let stale = cyrus_script::script::ScriptActorId {
        generation: 18,
        ..ids[0]
    };
    assert!(
        world
            .restore_original_actor_lists(&[(ids[1], &earlier), (stale, &objects[0])])
            .is_err()
    );
    assert_eq!(world.ordinary_actors([1024, 1024])?, &[ids[1], ids[0]]);
    // An owned position-link cache supplies the insertion point, independently
    // of the local coordinates. Detached cached storage must not do so.
    let mut linked = objects[0].clone();
    linked.body[0x21..0x25].copy_from_slice(&1u32.to_le_bytes());
    let mut link = [0u8; 60];
    link[..4].copy_from_slice(&objects[1].object_id.to_le_bytes());
    for (axis, value) in [1024i32 << 8, 0, 0].into_iter().enumerate() {
        link[16 + axis * 4..20 + axis * 4].copy_from_slice(&value.to_le_bytes());
    }
    linked.opaque_60 = Some(link);
    let bindings = [(ids[1], &earlier), (ids[0], &linked)];
    world.restore_original_actor_states(&bindings)?;
    world.restore_original_actor_lists(&bindings)?;
    assert_eq!(world.ordinary_actors([1024, 1024])?, &ids);
    linked.opaque_60.as_mut().unwrap()[..4].copy_from_slice(&(-1i32).to_le_bytes());
    let detached = [(ids[1], &earlier), (ids[0], &linked)];
    world.restore_original_actor_states(&detached)?;
    world.restore_original_actor_lists(&detached)?;
    assert_eq!(world.ordinary_actors([1024, 1024])?, &[ids[1], ids[0]]);
    Ok(())
}
