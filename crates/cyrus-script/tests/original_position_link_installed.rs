//! Current position-link state preserves allocation tails and independent histories.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
#[path = "support/packed_execution.rs"]
mod packed_execution;
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use rgpre::import::savegame::{load_save_slot, parse_save_objects};

#[test]
fn changed_position_link_state_binds_saved_owners_and_rejects_atomically() -> Result<()> {
    let Some(path) = std::env::var_os("CYRUS_ORIGINAL_SAVE") else {
        eprintln!("skipped: no original save supplied with CYRUS_ORIGINAL_SAVE");
        return Ok(());
    };
    let slot = load_save_slot(path)?;
    let install = cyrus_assets::install::GameInstall::locate(None)?;
    let worlds = cyrus_assets::scene::read_worlds(&install)?;
    let entry = worlds
        .entries
        .iter()
        .find(|entry| entry.index == slot.game.metadata.world_id)
        .context("saved world absent from WORLD.INI")?;
    let filename = entry
        .map
        .rsplit(['\\', '/'])
        .next()
        .context("saved map name absent")?;
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(
        cyrus_assets::scene::find_file(&install.root.join("maps"), filename)
            .context("installed map absent")?,
    )?)?;
    let scripts = cyrus_assets::script_export::prepare(&map, &install.root, entry.index)?;
    let section = slot
        .game
        .sections
        .iter()
        .find(|section| section.name == *b"SMOB")
        .context("SMOB absent")?;
    let objects = parse_save_objects(&section.data)?;
    let mut world = ScriptWorld::prepare(&scripts, 101)?;
    world.prepare_spatial()?;
    let mut bindings = Vec::new();
    for object in &objects {
        let mut matching =
            world
                .actors()
                .iter()
                .enumerate()
                .filter(|(_, actor)| match &actor.source {
                    ScriptActorSource::Player => object.object_id == -2,
                    ScriptActorSource::AlternatePlayer => object.object_id == -3,
                    ScriptActorSource::Camera => object.object_id == 2,
                    ScriptActorSource::Map(placement) => {
                        !placement.object_type.has_separate_record()
                            && object.object_id >= 0
                            && actor
                                .runtime_identifier
                                .is_some_and(|id| id as u16 == object.runtime_identifier())
                    }
                    _ => false,
                });
        let (index, _) = matching
            .next()
            .with_context(|| format!("saved actor {} has no native receiver", object.object_id))?;
        ensure!(matching.next().is_none(), "ambiguous actor receiver");
        let id = world.id(index)?;
        if matches!(
            world.actors()[index].source,
            ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
        ) {
            let spatial = object.actor_state()?.spatial;
            world.initialize_player_spatial(
                id,
                spatial.initial_position_q8,
                spatial.initial_angles.map(|v| (v & 2047) as u16),
            )?;
        }
        if matches!(world.actors()[index].source, ScriptActorSource::Camera) {
            let spatial = object.actor_state()?.spatial;
            world.initialize_camera_pose(cyrus_script::script::camera::CameraPose {
                position: spatial.initial_position_q8,
                angles: spatial.initial_angles,
            })?;
        }
        bindings.push((id, object));
    }
    let initialized: Vec<_> = objects
        .iter()
        .map(|object| rgpre::import::savegame::SaveActorBinding {
            object_id: object.object_id,
            runtime_identifier: object.runtime_identifier(),
        })
        .collect();
    let owners = rgpre::import::savegame::SaveActorOwners::bind(&objects, &initialized)?;
    let mut changed = objects.clone();
    let mut allocations = 0;
    for (index, record) in changed.iter_mut().enumerate() {
        let Some(link) = record.position_link()? else {
            continue;
        };
        let target = objects
            .iter()
            .find(|object| {
                Some(object.object_id) != link.owner && object.object_id != record.object_id
            })
            .context("distinct position-link owner required")?;
        let state = rgpre::import::savegame::SavePositionLink {
            owner: Some(target.object_id),
            offset_q8: link.offset_q8.map(|word| word.wrapping_add(257)),
            position_q8: link.position_q8.map(|word| word.wrapping_sub(31)),
            previous_position_q8: link.previous_position_q8.map(|word| word.wrapping_add(17)),
        };
        record.replace_position_link(initialized[index], state, &owners)?;
        let mut expected = objects[index].clone();
        for (bytes, value) in expected.opaque_60.as_mut().unwrap()[..40]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(
                std::iter::once(target.object_id)
                    .chain(state.offset_q8)
                    .chain(state.position_q8)
                    .chain(state.previous_position_q8),
            )
        {
            bytes.copy_from_slice(&value.to_le_bytes());
        }
        ensure!(
            *record == expected,
            "position-link replacement changed unrelated bytes"
        );
        allocations += 1;
    }
    ensure!(
        allocations > 0,
        "authentic position-link allocation required"
    );
    let changed_bindings: Vec<_> = bindings
        .iter()
        .zip(&changed)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_actor_states(&changed_bindings)?;
    let expected: Vec<_> = changed
        .iter()
        .map(|o| o.position_link())
        .collect::<std::result::Result<_, _>>()?;
    ensure!(
        world.export_original_position_links(&bindings)? == expected,
        "native current link identities lost"
    );
    let capture = |world: &ScriptWorld| -> Result<Vec<_>> {
        bindings
            .iter()
            .map(|(id, _)| Ok(serde_json::to_value(world.spatial(*id)?)?))
            .collect()
    };
    let snapshot = capture(&world)?;
    let other_generation = ScriptWorld::prepare(&scripts, 102)?;
    let mut stale = bindings.clone();
    stale[0].0 = other_generation.id(bindings[0].0.index)?;
    ensure!(
        world.export_original_position_link_owners(&stale).is_err(),
        "stale receiver accepted"
    );
    let mut duplicate = bindings.clone();
    duplicate[1] = duplicate[0];
    ensure!(
        world
            .export_original_position_link_owners(&duplicate)
            .is_err(),
        "ambiguous owner accepted"
    );
    let foreign_target = changed
        .iter()
        .filter_map(|object| object.position_link().ok().flatten()?.owner)
        .next()
        .context("changed target required")?;
    let foreign: Vec<_> = bindings
        .iter()
        .copied()
        .filter(|(_, object)| object.object_id != foreign_target)
        .collect();
    ensure!(
        world
            .export_original_position_link_owners(&foreign)
            .is_err(),
        "foreign target accepted"
    );
    let mut malformed = changed.clone();
    let link_index = malformed
        .iter()
        .position(|o| o.opaque_60.is_some())
        .unwrap();
    malformed[link_index].opaque_60.as_mut().unwrap()[..4].copy_from_slice(&i32::MAX.to_le_bytes());
    let malformed_bindings: Vec<_> = bindings
        .iter()
        .zip(&malformed)
        .map(|((id, _), object)| (*id, object))
        .collect();
    ensure!(
        world
            .restore_original_actor_states(&malformed_bindings)
            .is_err(),
        "foreign packed target accepted"
    );
    ensure!(
        capture(&world)? == snapshot,
        "failed reference transaction mutated native state"
    );
    let section = |name| -> Result<&[u8]> {
        Ok(&slot
            .game
            .sections
            .iter()
            .find(|s| s.name == name)
            .context("required script record absent")?
            .data)
    };
    let codes = rgpre::import::savegame::parse_save_code_owners(section(*b"SMCO")?)?;
    let locals = rgpre::import::savegame::parse_save_script_locals(section(*b"SVRG")?)?;
    let execution = packed_execution::admit(&scripts, &objects, &codes, &locals)?;
    let bytes = execution.encode_actor_spatial_models(&world, &bindings)?;
    let decoded = parse_save_objects(&bytes)?;
    ensure!(
        decoded == changed,
        "position-link inverse changed unrelated record state"
    );
    let decoded_bindings: Vec<_> = bindings
        .iter()
        .zip(&decoded)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_actor_states(&decoded_bindings)?;
    ensure!(
        world.export_original_position_links(&bindings)? == expected,
        "decode/import lost current identity"
    );
    // Detached records retain their actual offset and both cache histories.
    let mut detached = changed.clone();
    for (index, record) in detached.iter_mut().enumerate() {
        if record.position_link()?.is_some() {
            record.replace_position_link_owner(initialized[index], None, &owners)?;
        }
    }
    let detached_bindings: Vec<_> = bindings
        .iter()
        .zip(&detached)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_actor_states(&detached_bindings)?;
    ensure!(
        world
            .export_original_position_link_owners(&bindings)?
            .iter()
            .all(Option::is_none),
        "null link identity lost"
    );
    ensure!(
        parse_save_objects(&execution.encode_actor_spatial_models(&world, &bindings)?)? == detached,
        "null transition changed unrelated complete record"
    );
    // Reattach a retained detached allocation with a new offset and independent histories.
    let mut reattached = detached.clone();
    for (index, record) in reattached.iter_mut().enumerate() {
        if let Some(mut state) = record.position_link()? {
            state.owner = changed[index].position_link()?.unwrap().owner;
            state.offset_q8 = state.offset_q8.map(|word| word.wrapping_sub(513));
            state.position_q8 = state.position_q8.map(|word| word.wrapping_add(67));
            state.previous_position_q8 =
                state.previous_position_q8.map(|word| word.wrapping_sub(79));
            record.replace_position_link(initialized[index], state, &owners)?;
        }
    }
    let reattached_bindings: Vec<_> = bindings
        .iter()
        .zip(&reattached)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_actor_states(&reattached_bindings)?;
    let packed = execution.encode_actor_spatial_models(&world, &bindings)?;
    let reimported = parse_save_objects(&packed)?;
    ensure!(
        reimported == reattached,
        "reattach changed unrelated record bytes"
    );
    let reimported_bindings: Vec<_> = bindings
        .iter()
        .zip(&reimported)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_actor_states(&reimported_bindings)?;
    ensure!(
        execution.encode_actor_spatial_models(&world, &bindings)? == packed,
        "reattach decode/import lost current link state"
    );
    // Complete current allocation contexts are independent of all six task slots.
    let mut created = reattached.clone();
    let absent_index = objects
        .iter()
        .position(|o| o.opaque_60.is_none())
        .context("authentic actor without allocation required")?;
    let state = rgpre::import::savegame::SavePositionLinkAllocation {
        link: rgpre::import::savegame::SavePositionLink {
            owner: Some(objects[link_index].object_id),
            offset_q8: [17, -29, 41],
            position_q8: [53, -67, 79],
            previous_position_q8: [-83, 97, -101],
        },
        command: rgpre::import::savegame::SavePositionLinkCommand {
            invocation_words: [17, u32::MAX, 1 << 31, u32::MAX - 127],
            point_value: u32::MAX - 29,
        },
    };
    created[absent_index].replace_position_link_allocation(
        initialized[absent_index],
        Some(state),
        &owners,
    )?;
    let created_bindings: Vec<_> = bindings
        .iter()
        .zip(&created)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&created_bindings)?;
    let contexts = world.export_original_position_link_allocations(&bindings)?;
    ensure!(
        contexts[absent_index] == Some(state),
        "native allocation command bits lost"
    );
    let created_bytes = execution.encode_actor_spatial_models(&world, &bindings)?;
    let imported = parse_save_objects(&created_bytes)?;
    ensure!(
        imported == created,
        "allocation creation changed unrelated bytes"
    );
    let mut removed = created.clone();
    removed[link_index].replace_position_link_allocation(initialized[link_index], None, &owners)?;
    let removed_bindings: Vec<_> = bindings
        .iter()
        .zip(&removed)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&removed_bindings)?;
    ensure!(
        world.export_original_position_link_allocations(&bindings)?[link_index].is_none(),
        "removed allocation retained command storage"
    );
    ensure!(
        parse_save_objects(&execution.encode_actor_spatial_models(&world, &bindings)?)? == removed,
        "allocation removal changed unrelated bytes"
    );
    // Invalid complete framing rejects the entire native import before mutation.
    let before = capture(&world)?;
    let mut malformed = removed.clone();
    malformed[absent_index].body[0x21..0x25].copy_from_slice(&2u32.to_le_bytes());
    let malformed_bindings: Vec<_> = bindings
        .iter()
        .zip(&malformed)
        .map(|((id, _), record)| (*id, record))
        .collect();
    ensure!(
        world
            .restore_original_actor_states(&malformed_bindings)
            .is_err(),
        "malformed allocation admitted"
    );
    ensure!(
        capture(&world)? == before,
        "failed complete allocation import mutated native state"
    );
    eprintln!(
        "world{} changed native position-link state {allocations} allocations / {} owners",
        entry.index,
        decoded.len()
    );
    Ok(())
}
