//! Typed native actor restoration against an explicitly supplied original save.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
#[path = "support/packed_execution.rs"]
mod packed_execution;
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use rgpre::import::savegame::{load_save_slot, parse_save_objects};

#[test]
fn changed_script_control_captures_native_masks_and_rejects_stale_identity() -> Result<()> {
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
    let originals = objects.clone();
    let mut changed = objects.clone();
    for record in &mut changed {
        let owner = rgpre::import::savegame::SaveActorBinding {
            object_id: record.object_id,
            runtime_identifier: record.runtime_identifier(),
        };
        let bits = record.actor_state()?.controller.script_control ^ 255;
        record.replace_script_control(owner, bits)?;
    }
    let changed_bindings: Vec<_> = bindings
        .iter()
        .zip(&changed)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&changed_bindings)?;
    let other_generation = ScriptWorld::prepare(&scripts, 102)?;
    let before = serde_json::to_value(
        world
            .actors()
            .iter()
            .map(|a| a.control_state())
            .collect::<Vec<_>>(),
    )?;
    let mut output = originals.clone();
    for (((id, original), expected), record) in bindings.iter().zip(&changed).zip(&mut output) {
        let owner = rgpre::import::savegame::SaveActorBinding {
            object_id: original.object_id,
            runtime_identifier: original.runtime_identifier(),
        };
        let control = world.export_original_actor_script_control(*id, owner)?;
        ensure!(
            control.bits() == expected.actor_state()?.controller.script_control,
            "native mask lost bits"
        );
        record.replace_script_control(owner, control.bits())?;
        for wrong in [
            rgpre::import::savegame::SaveActorBinding {
                object_id: owner.object_id.wrapping_add(1),
                ..owner
            },
            rgpre::import::savegame::SaveActorBinding {
                runtime_identifier: owner.runtime_identifier.wrapping_add(1),
                ..owner
            },
        ] {
            ensure!(
                world
                    .export_original_actor_script_control(*id, wrong)
                    .is_err(),
                "mismatched owner accepted"
            );
        }
        let stale = other_generation.id(id.index)?;
        ensure!(
            world
                .export_original_actor_script_control(stale, owner)
                .is_err(),
            "stale generation accepted"
        );
    }
    ensure!(
        serde_json::to_value(
            world
                .actors()
                .iter()
                .map(|a| a.control_state())
                .collect::<Vec<_>>()
        )? == before,
        "capture/rejection mutated native state"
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
    let execution = packed_execution::admit(&scripts, &originals, &codes, &locals)?;
    let bytes = execution.encode_actor_spatial_models(&world, &bindings)?;
    ensure!(
        parse_save_objects(&bytes)? == output,
        "production execution join lost current script-control"
    );
    let decoded = parse_save_objects(&bytes)?;
    ensure!(
        decoded == changed,
        "script-control export changed unrelated packed state"
    );
    let decoded_bindings: Vec<_> = bindings
        .iter()
        .zip(&decoded)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&decoded_bindings)?;
    for ((id, _), record) in bindings.iter().zip(&decoded) {
        let owner = rgpre::import::savegame::SaveActorBinding {
            object_id: record.object_id,
            runtime_identifier: record.runtime_identifier(),
        };
        ensure!(
            world
                .export_original_actor_script_control(*id, owner)?
                .bits()
                == record.actor_state()?.controller.script_control,
            "packed decode/import lost native script-control"
        );
    }
    eprintln!(
        "world{} changed native script-control roundtrip {} owners",
        entry.index,
        decoded.len()
    );
    Ok(())
}
