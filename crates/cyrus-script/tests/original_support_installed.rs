//! Typed native actor restoration against an explicitly supplied original save.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
#[path = "support/packed_execution.rs"]
mod packed_execution;
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use rgpre::import::savegame::{load_save_slot, parse_save_objects};

#[test]
fn changed_support_references_bind_saved_owners_and_reject_atomically() -> Result<()> {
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
    world.restore_original_actor_states(&bindings)?;
    let original_bindings: Vec<_> = objects
        .iter()
        .map(|object| rgpre::import::savegame::SaveActorBinding {
            object_id: object.object_id,
            runtime_identifier: object.runtime_identifier(),
        })
        .collect();
    let owners = rgpre::import::savegame::SaveActorOwners::bind(&objects, &original_bindings)?;
    let mut changed = objects.clone();
    for (index, record) in changed.iter_mut().enumerate() {
        let target = bindings
            .iter()
            .enumerate()
            .find(|(candidate, (_, object))| {
                *candidate != index && Some(object.object_id) != record.support_object_id()
            })
            .context("distinct changed support owner absent")?
            .1;
        world.set_model_support(
            bindings[index].0,
            cyrus_script::script::ModelSupportOwners {
                actor: Some(target.0),
                static_placement: None,
            },
        )?;
        record.replace_support(original_bindings[index], Some(target.1.object_id), &owners)?;
    }
    let before: Vec<_> = bindings
        .iter()
        .map(|(id, _)| world.model_support(*id))
        .collect::<Result<_>>()?;
    let expected: Vec<_> = changed
        .iter()
        .map(|object| object.support_object_id())
        .collect();
    ensure!(
        world.export_original_actor_supports(&bindings)? == expected,
        "native reference identity lost"
    );
    let other_generation = ScriptWorld::prepare(&scripts, 102)?;
    let mut stale = bindings.clone();
    stale[0].0 = other_generation.id(bindings[0].0.index)?;
    ensure!(
        world.export_original_actor_supports(&stale).is_err(),
        "stale receiver accepted"
    );
    let mut duplicate = bindings.clone();
    duplicate[1] = duplicate[0];
    ensure!(
        world.export_original_actor_supports(&duplicate).is_err(),
        "duplicate owner accepted"
    );
    ensure!(
        world
            .export_original_actor_supports(&bindings[1..])
            .is_err(),
        "missing supporting owner accepted"
    );
    ensure!(
        world
            .set_model_support(
                bindings[0].0,
                cyrus_script::script::ModelSupportOwners {
                    actor: Some(other_generation.id(bindings[1].0.index)?),
                    static_placement: None,
                }
            )
            .is_err(),
        "stale support target accepted"
    );
    if let Some((index, _)) = world
        .actors()
        .iter()
        .enumerate()
        .find(|(index, _)| !bindings.iter().any(|(id, _)| id.index == *index))
    {
        world.set_model_support(
            bindings[0].0,
            cyrus_script::script::ModelSupportOwners {
                actor: Some(world.id(index)?),
                static_placement: None,
            },
        )?;
        ensure!(
            world.export_original_actor_supports(&bindings).is_err(),
            "unretained support target accepted"
        );
        world.set_model_support(bindings[0].0, before[0])?;
    }
    ensure!(
        bindings
            .iter()
            .map(|(id, _)| world.model_support(*id))
            .collect::<Result<Vec<_>>>()?
            == before,
        "capture or rejected support edit mutated native state"
    );
    let section = |name| -> Result<&[u8]> {
        Ok(&slot
            .game
            .sections
            .iter()
            .find(|s| s.name == name)
            .context("required script section absent")?
            .data)
    };
    let codes = rgpre::import::savegame::parse_save_code_owners(section(*b"SMCO")?)?;
    let locals = rgpre::import::savegame::parse_save_script_locals(section(*b"SVRG")?)?;
    let execution = packed_execution::admit(&scripts, &objects, &codes, &locals)?;
    let bytes = execution.encode_actor_spatial_models(&world, &bindings)?;
    let decoded = parse_save_objects(&bytes)?;
    ensure!(
        decoded == changed,
        "support inverse changed unrelated packed state"
    );
    let decoded_bindings: Vec<_> = bindings
        .iter()
        .zip(&decoded)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&decoded_bindings)?;
    ensure!(
        world.export_original_actor_supports(&decoded_bindings)? == expected,
        "packed support decode/import lost identities"
    );
    for (id, _) in &bindings {
        world.set_model_support(*id, Default::default())?;
    }
    ensure!(
        world
            .export_original_actor_supports(&bindings)?
            .iter()
            .all(Option::is_none),
        "null support lost"
    );
    let null_bytes = execution.encode_actor_spatial_models(&world, &bindings)?;
    let null_records = parse_save_objects(&null_bytes)?;
    for (record, original) in null_records.iter().zip(&objects) {
        let mut restored = record.clone();
        restored.replace_support(
            rgpre::import::savegame::SaveActorBinding {
                object_id: original.object_id,
                runtime_identifier: original.runtime_identifier(),
            },
            original.support_object_id(),
            &owners,
        )?;
        ensure!(
            &restored == original,
            "null inverse changed unrelated bytes"
        );
    }
    eprintln!(
        "world{} changed native support-reference roundtrip {} owners",
        entry.index,
        decoded.len()
    );
    Ok(())
}
