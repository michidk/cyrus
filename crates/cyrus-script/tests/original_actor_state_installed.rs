//! Typed native actor restoration against an explicitly supplied original save.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
#[path = "support/packed_execution.rs"]
mod packed_execution;
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use rgpre::import::savegame::{load_save_slot, parse_save_objects};

#[test]
fn retained_actor_population_restores_without_callbacks() -> Result<()> {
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
    ensure!(
        world.export_original_actor_spatial(&bindings).is_err(),
        "fresh missing histories were synthesized"
    );
    for (id, object) in &bindings {
        ensure!(
            world
                .export_original_actor_model_transform(
                    *id,
                    rgpre::import::savegame::SaveActorBinding {
                        object_id: object.object_id,
                        runtime_identifier: object.runtime_identifier(),
                    },
                )
                .is_err(),
            "fresh missing model cache was synthesized"
        );
    }
    world.restore_original_actor_states(&bindings)?;
    let exported = world.export_original_actor_spatial(&bindings)?;
    for ((binding, state), (_, object)) in exported.iter().zip(&bindings) {
        ensure!(
            binding.object_id == object.object_id
                && binding.runtime_identifier == object.runtime_identifier(),
            "spatial identity lost"
        );
        ensure!(
            *state == object.actor_state()?.spatial,
            "retained spatial fields did not roundtrip"
        );
        let model = world.export_original_actor_model_transform(
            bindings
                .iter()
                .find(|(_, candidate)| candidate.object_id == binding.object_id)
                .context("model native binding absent")?
                .0,
            rgpre::import::savegame::SaveActorBinding {
                object_id: binding.object_id,
                runtime_identifier: binding.runtime_identifier,
            },
        )?;
        ensure!(
            model == object.actor_state()?.model_transform,
            "cached model bits lost on inverse"
        );
    }
    let player = world.select_player(false)?;
    let original_position = world.spatial(player)?.local.position;
    let changed_position = original_position.map(|word| word.wrapping_add(123));
    world.place_selected_player(changed_position, 731)?;
    world.snapshot_spatial(player)?;
    let changed = world.export_original_actor_spatial(&bindings)?;
    let player_object = bindings
        .iter()
        .find(|(id, _)| *id == player)
        .context("selected player record absent")?
        .1;
    let expected_model_owner = || rgpre::import::savegame::SaveActorBinding {
        object_id: player_object.object_id,
        runtime_identifier: player_object.runtime_identifier(),
    };
    ensure!(
        world.export_original_actor_model_transform(player, expected_model_owner())?
            == player_object.actor_state()?.model_transform,
        "logical placement refreshed the independently retained model cache"
    );
    let files = cyrus_assets::native::Files::open(&install)?;
    let key = format!("{}.scripts", entry.index);
    let prepared = cyrus_assets::game::prepare(&files, &key)?;
    let animations: cyrus_assets::animation::Animations =
        serde_json::from_slice(&prepared[&format!("{}.animations", entry.index)])?;
    // Saved exclusion can suppress model publication. Preserve the retained cache
    // above; exercise changed publication on a fresh native owner
    // from the same installed scripts, without changing the saved exclusion flag.
    let mut model_world = ScriptWorld::prepare(&scripts, 103)?;
    model_world.prepare_spatial()?;
    let model_player = model_world.select_player(false)?;
    let saved_spatial = player_object.actor_state()?.spatial;
    model_world.initialize_player_spatial(
        model_player,
        saved_spatial.initial_position_q8,
        saved_spatial.initial_angles.map(|v| (v & 2047) as u16),
    )?;
    model_world.place_selected_player(changed_position, 731)?;
    model_world.prepare_player_model_resources(model_player, &animations)?;
    model_world.initialize_player_animation(model_player, &animations, 0, &mut |_| Ok(()))?;
    model_world.refresh_model_presentations(&animations, &[model_player])?;
    let native_model = model_world
        .model_position(model_player)?
        .context("changed player model position absent")?;
    let changed_model =
        model_world.export_original_actor_model_transform(model_player, expected_model_owner())?;
    ensure!(
        changed_model.translation_bits == native_model.map(f32::to_bits)
            && changed_model != player_object.actor_state()?.model_transform,
        "changed cached model replaced with original values"
    );
    let mut wrong_model_owner = expected_model_owner();
    wrong_model_owner.object_id = i32::MAX;
    ensure!(
        model_world
            .export_original_actor_model_transform(model_player, wrong_model_owner)
            .is_err(),
        "foreign cached model owner accepted"
    );
    ensure!(
        model_world.export_original_actor_model_transform(model_player, expected_model_owner())?
            == changed_model,
        "failed cached model export changed state"
    );

    let player_record = changed
        .iter()
        .find(|(owner, _)| owner.object_id == -2)
        .context("player spatial inverse absent")?
        .1;
    ensure!(
        player_record.position_q8 == changed_position
            && player_record.previous_position_q8 == changed_position
            && player_record.angles[1] == 731
            && player_record.stable_validity == 0
            && player_record.stable_position_q8.is_none(),
        "current changed spatial fields replaced with initial values"
    );
    let before: Vec<_> = bindings
        .iter()
        .map(|(id, _)| serde_json::to_value(world.spatial(*id)?).map_err(anyhow::Error::from))
        .collect::<Result<_>>()?;
    let mut duplicate = bindings.clone();
    duplicate.push(bindings[0]);
    ensure!(
        world.export_original_actor_spatial(&duplicate).is_err(),
        "duplicate native owner accepted"
    );
    let mut wrong_owner = bindings[0].1.clone();
    wrong_owner.object_id = i32::MAX;
    let mut wrong = bindings.clone();
    wrong[0] = (bindings[0].0, &wrong_owner);
    ensure!(
        world.export_original_actor_spatial(&wrong).is_err(),
        "foreign object identity accepted"
    );
    let other_generation = ScriptWorld::prepare(&scripts, 102)?;
    let stale = other_generation.id(bindings[0].0.index)?;
    ensure!(
        world
            .export_original_actor_spatial(&[(stale, bindings[0].1)])
            .is_err(),
        "stale generation admitted"
    );
    let after: Vec<_> = bindings
        .iter()
        .map(|(id, _)| serde_json::to_value(world.spatial(*id)?).map_err(anyhow::Error::from))
        .collect::<Result<_>>()?;
    ensure!(
        before == after,
        "failed spatial export mutated native histories"
    );
    // The packed writer joins native pose/cache values with the immutable execution
    // admission; retained controller/reference/opaque state is not regenerated.
    let codes = rgpre::import::savegame::parse_save_code_owners(
        &slot
            .game
            .sections
            .iter()
            .find(|s| s.name == *b"SMCO")
            .context("SMCO absent")?
            .data,
    )?;
    let locals = rgpre::import::savegame::parse_save_script_locals(
        &slot
            .game
            .sections
            .iter()
            .find(|s| s.name == *b"SVRG")
            .context("SVRG absent")?
            .data,
    )?;
    let execution = packed_execution::admit(&scripts, &objects, &codes, &locals)?;
    let changed_execution =
        packed_execution::admit_with_change(&scripts, &objects, &codes, &locals, true)?;
    let execution_bytes = changed_execution.encode_actor_spatial_models(&world, &bindings)?;
    let execution_records = parse_save_objects(&execution_bytes)?;
    let imported_execution =
        packed_execution::admit(&scripts, &execution_records, &codes, &locals)?;
    ensure!(
        imported_execution.actors().len() == changed_execution.actors().len(),
        "packed execution import census differs"
    );
    for (actual, expected) in imported_execution
        .actors()
        .iter()
        .zip(changed_execution.actors())
    {
        ensure!(
            actual.object_id == expected.object_id
                && actual.runtime_identifier == expected.runtime_identifier
                && actual.local_offset == expected.local_offset
                && actual.continuation == expected.continuation
                && actual.tasks == expected.tasks,
            "changed packed continuation/task decode/import lost state"
        );
    }
    for (record, original) in execution_records.iter().zip(&objects) {
        let owner = rgpre::import::savegame::SaveActorBinding {
            object_id: original.object_id,
            runtime_identifier: original.runtime_identifier(),
        };
        let mut restored = record.clone();
        restored.replace_execution(owner, original.script_continuation(), original.task_slots())?;
        let original_state = original.actor_state()?;
        restored.replace_spatial_model(
            owner,
            original_state.spatial,
            original_state.model_transform,
        )?;
        ensure!(
            &restored == original,
            "execution replacement changed unrelated record bytes"
        );
    }
    let before_records = objects.clone();
    let bytes = execution.encode_actor_spatial_models(&world, &bindings)?;
    let packed = parse_save_objects(&bytes)?;
    ensure!(packed.len() == objects.len(), "packed actor census changed");
    for (((owner, spatial), packed), original) in changed.iter().zip(&packed).zip(&objects) {
        ensure!(
            packed.actor_state()?.spatial == *spatial,
            "changed native spatial lost in packed record"
        );
        ensure!(
            packed.actor_state()?.model_transform
                == world.export_original_actor_model_transform(
                    bindings
                        .iter()
                        .find(|(_, o)| o.object_id == owner.object_id)
                        .context("binding absent")?
                        .0,
                    *owner,
                )?,
            "packed model cache differs"
        );
        ensure!(
            packed.script_continuation() == original.script_continuation()
                && packed.task_slots() == original.task_slots(),
            "packed execution changed"
        );
        let mut restored = packed.clone();
        let original_state = original.actor_state()?;
        restored.replace_spatial_model(
            *owner,
            original_state.spatial,
            original_state.model_transform,
        )?;
        ensure!(
            &restored == original,
            "packed replacement lost controller/reference/tail bytes"
        );
    }
    let packed_bindings: Vec<_> = bindings
        .iter()
        .zip(&packed)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&packed_bindings)?;
    ensure!(
        world.export_original_actor_spatial(&packed_bindings)? == changed,
        "changed packed decode/import lost native histories"
    );
    // Fresh model publication has a separate lifetime; write its actual changed
    // cache and then import it without clearing any retained exclusion flag.
    let model_execution = packed_execution::admit(&scripts, &objects, &codes, &locals)?;
    // The complete native population comes from the restored world. Only its
    // selected cache is refreshed through the public lifecycle where supported.
    let mut model_record = player_object.clone();
    model_record.replace_spatial_model(expected_model_owner(), player_record, changed_model)?;
    let decoded_model = parse_save_objects(&rgpre::import::savegame::encode_save_objects(&[
        model_record,
    ])?)?
    .remove(0);
    ensure!(
        decoded_model.actor_state()?.model_transform == changed_model,
        "changed model packed decode lost bits"
    );
    let mut changed_records = packed.clone();
    let player_index = changed_records
        .iter()
        .position(|o| o.object_id == player_object.object_id)
        .context("player missing")?;
    changed_records[player_index] = decoded_model;
    let model_bindings: Vec<_> = bindings
        .iter()
        .zip(&changed_records)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&model_bindings)?;
    ensure!(
        world.export_original_actor_model_transform(player, expected_model_owner())?
            == changed_model,
        "changed packed model import lost cache bits"
    );
    ensure!(
        model_execution
            .encode_actor_spatial_models(&world, &bindings)
            .is_ok(),
        "current changed model failed packed export"
    );
    let mut stale_bindings = bindings.clone();
    stale_bindings[0].0 = stale;
    let stale_error = format!(
        "{:#}",
        execution
            .encode_actor_spatial_models(&world, &stale_bindings)
            .unwrap_err()
    );
    ensure!(
        stale_error.contains("generation"),
        "stale identity rejected at wrong boundary: {stale_error}"
    );
    for rejected in [&wrong[..], &duplicate[..]] {
        ensure!(
            execution
                .encode_actor_spatial_models(&world, rejected)
                .is_err(),
            "stale/ambiguous packed bindings accepted"
        );
    }
    let before_negative = world.export_original_actor_spatial(&bindings)?;
    let before_negative_model =
        world.export_original_actor_model_transform(player, expected_model_owner())?;
    let mut malformed = objects.clone();
    malformed[0].opaque_60 = if malformed[0].opaque_60.is_some() {
        None
    } else {
        Some([0; 60])
    };
    let malformed_bindings: Vec<_> = bindings
        .iter()
        .zip(&malformed)
        .map(|((id, _), record)| (*id, record))
        .collect();
    ensure!(
        execution
            .encode_actor_spatial_models(&world, &malformed_bindings)
            .is_err(),
        "changed retained records accepted"
    );
    let mut malformed_record = player_object.clone();
    malformed_record.opaque_60 = if malformed_record.opaque_60.is_some() {
        None
    } else {
        Some([0; 60])
    };
    let malformed_before = malformed_record.clone();
    ensure!(
        malformed_record
            .replace_spatial_model(expected_model_owner(), player_record, changed_model)
            .is_err(),
        "malformed link shape accepted by packed writer"
    );
    ensure!(
        malformed_record == malformed_before,
        "malformed link rejection changed record"
    );
    let mut record = player_object.clone();
    let before = record.clone();
    let mut contradictory = player_record;
    contradictory.stable_position_q8 = Some([i32::MIN; 3]);
    ensure!(
        record
            .replace_spatial_model(expected_model_owner(), contradictory, changed_model)
            .is_err(),
        "contradictory stable history accepted"
    );
    for matrix in [false, true] {
        let mut bad = changed_model;
        if matrix {
            bad.matrix_bits[2][2] = f32::INFINITY.to_bits();
        } else {
            bad.translation_bits[1] = f32::NAN.to_bits();
        }
        ensure!(
            record
                .replace_spatial_model(expected_model_owner(), player_record, bad)
                .is_err(),
            "nonfinite packed state accepted"
        );
        ensure!(
            record == before,
            "rejected packed replacement mutated record"
        );
    }
    ensure!(
        objects == before_records,
        "packed export mutated retained originals"
    );
    ensure!(
        world.export_original_actor_spatial(&bindings)? == before_negative
            && world.export_original_actor_model_transform(player, expected_model_owner())?
                == before_negative_model,
        "rejected packed export changed native state"
    );
    eprintln!(
        "world{} packed native spatial/model roundtrip {} owners",
        scripts.world,
        objects.len()
    );
    // Existing restoration checks below use the authentic original state again.
    world.restore_original_actor_states(&bindings)?;
    for (id, object) in bindings {
        let saved = object.actor_state()?;
        let state = world.spatial(id)?;
        assert_eq!(state.local.position, saved.spatial.position_q8);
        assert_eq!(state.local.angles, saved.spatial.angles);
        assert_eq!(
            state.previous_local_position,
            saved.spatial.previous_position_q8
        );
        assert_eq!(state.angle_history, saved.spatial.previous_angles);
        assert_eq!(state.initial_angles, saved.spatial.initial_angles);
        assert_eq!(
            state.water_rollback_position,
            Some(saved.spatial.water_rollback_position_q8)
        );
        let control = world.actors()[id.index]
            .control_state()
            .context("controller absent")?;
        assert_eq!(control.object_update_excluded, saved.controller.active != 0);
        assert_eq!(control.move_counter, saved.controller.movement_counter);
        assert_eq!(
            control.stable_local_position,
            saved.spatial.stored_stable_position_q8
        );
        assert_eq!(
            control.torch_saved,
            saved.controller.extinguished_torch_timer
        );
        world.snapshot_spatial(id)?;
        assert_eq!(
            world.spatial(id)?.previous_local_position,
            saved.spatial.position_q8
        );
    }
    eprintln!(
        "restored {} original actor spatial/controller owners without executing callbacks",
        objects.len()
    );
    Ok(())
}
