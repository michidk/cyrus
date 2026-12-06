//! Typed native actor restoration against an explicitly supplied original save.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
#[path = "support/packed_execution.rs"]
mod packed_execution;
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use rgpre::import::savegame::{load_save_slot, parse_save_objects};

#[test]
fn complete_controller_roundtrip_rejects_conflicting_execution_anchor() -> Result<()> {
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
    let first_scripted = objects
        .iter()
        .find(|object| object.script_continuation().data != 0)
        .context("scripted owner required for shared Anchor control")?
        .object_id;
    let originals = objects.clone();
    let original_bytes = rgpre::import::savegame::encode_save_objects(&originals)?;
    let first_owner = rgpre::import::savegame::SaveActorBinding {
        object_id: objects[0].object_id,
        runtime_identifier: objects[0].runtime_identifier(),
    };
    ensure!(
        world
            .export_original_actor_controller(bindings[0].0, first_owner)
            .is_err(),
        "unestablished controller fields were synthesized"
    );
    let mut changed = objects.clone();
    for record in &mut changed {
        let owner = rgpre::import::savegame::SaveActorBinding {
            object_id: record.object_id,
            runtime_identifier: record.runtime_identifier(),
        };
        let mut controller = changed_controller(record.actor_state()?.controller);
        if record.object_id == first_scripted {
            controller.anchor = controller.anchor.wrapping_add(1);
        }
        record.replace_controller(owner, controller)?;
    }
    let changed_bindings: Vec<_> = bindings
        .iter()
        .zip(&changed)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_actor_states(&changed_bindings)?;
    let before = serde_json::to_value(
        world
            .actors()
            .iter()
            .map(|actor| actor.control_state())
            .collect::<Vec<_>>(),
    )?;
    let foreign = ScriptWorld::prepare(&scripts, 102)?;
    for ((id, original), expected) in bindings.iter().zip(&changed) {
        let owner = rgpre::import::savegame::SaveActorBinding {
            object_id: original.object_id,
            runtime_identifier: original.runtime_identifier(),
        };
        ensure!(
            world.export_original_actor_controller(*id, owner)?
                == expected.actor_state()?.controller,
            "current native controller field lost for {}",
            original.object_id
        );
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
                world.export_original_actor_controller(*id, wrong).is_err(),
                "foreign controller owner accepted"
            );
        }
        ensure!(
            world
                .export_original_actor_controller(foreign.id(id.index)?, owner)
                .is_err(),
            "stale controller generation accepted"
        );
    }
    let section = |name| -> Result<&[u8]> {
        Ok(&slot
            .game
            .sections
            .iter()
            .find(|section| section.name == name)
            .context("execution record absent")?
            .data)
    };
    let codes = rgpre::import::savegame::parse_save_code_owners(section(*b"SMCO")?)?;
    let locals = rgpre::import::savegame::parse_save_script_locals(section(*b"SVRG")?)?;
    let baseline = packed_execution::admit(&scripts, &objects, &codes, &locals)?;
    let error = baseline
        .encode_actor_spatial_models(&world, &bindings)
        .err()
        .context("conflicting controller/execution Anchor was silently overwritten")?;
    ensure!(format!("{error:#}").contains("Anchor"), "{error:#}");
    let execution = packed_execution::admit_with_change(&scripts, &objects, &codes, &locals, true)?;
    let encoded = execution.encode_actor_spatial_models(&world, &bindings)?;
    let decoded = parse_save_objects(&encoded)?;
    let mut expected = changed.clone();
    for current in execution.actors() {
        let record = expected
            .iter_mut()
            .find(|record| {
                record.object_id == current.object_id
                    && record.runtime_identifier() == current.runtime_identifier
            })
            .context("execution owner absent")?;
        record.replace_execution(
            rgpre::import::savegame::SaveActorBinding {
                object_id: current.object_id,
                runtime_identifier: current.runtime_identifier,
            },
            current.continuation,
            current.tasks,
        )?;
    }
    ensure!(
        decoded == expected,
        "controller packing changed unrelated record bytes or dropped native fields"
    );
    let decoded_bindings: Vec<_> = bindings
        .iter()
        .zip(&decoded)
        .map(|((id, _), record)| (*id, record))
        .collect();
    world.restore_original_actor_states(&decoded_bindings)?;
    ensure!(
        execution.encode_actor_spatial_models(&world, &bindings)? == encoded,
        "packed/native controller reimport changed values"
    );
    ensure!(
        serde_json::to_value(
            world
                .actors()
                .iter()
                .map(|actor| actor.control_state())
                .collect::<Vec<_>>()
        )? == before,
        "controller capture, rejection or reimport changed native state"
    );
    ensure!(
        rgpre::import::savegame::encode_save_objects(&originals)? == original_bytes,
        "input records changed"
    );
    eprintln!(
        "world{} complete native controller inverse {} owners; conflicting shared Anchor rejected",
        entry.index,
        objects.len()
    );
    Ok(())
}

fn changed_controller(
    mut state: rgpre::import::savegame::SaveActorController,
) -> rgpre::import::savegame::SaveActorController {
    state.script_control = state.script_control.wrapping_add(17);
    state.heading_change = state.heading_change.wrapping_add(17);
    state.rope_wait = state.rope_wait.wrapping_add(17);
    state.sliding_state = state.sliding_state.wrapping_add(17);
    state.falling_state = state.falling_state.wrapping_add(17);
    state.queued_motion = state.queued_motion.wrapping_add(17);
    state.living_state = state.living_state.wrapping_add(17);
    state.extra_time = state.extra_time.wrapping_add(17);
    state.pending_action = state.pending_action.wrapping_add(17);
    state.accepted_action = state.accepted_action.wrapping_add(17);
    state.action_time = state.action_time.wrapping_add(17);
    state.arms_time = state.arms_time.wrapping_add(17);
    state.jump_time = state.jump_time.wrapping_add(17);
    state.jump_height = state.jump_height.wrapping_add(17);
    state.fall_origin_q8 = state.fall_origin_q8.wrapping_add(17);
    state.fall_timer = state.fall_timer.wrapping_add(17);
    state.accumulated_displacement_q8 = state.accumulated_displacement_q8.wrapping_add(17);
    state.last_direction = state.last_direction.wrapping_add(17);
    state.movement_counter = state.movement_counter.wrapping_add(17);
    state.collision_response = state.collision_response.wrapping_add(17);
    state.collision_age = state.collision_age.wrapping_add(17);
    state.overlap_identifier = state.overlap_identifier.wrapping_add(17);
    state.surface = state.surface.wrapping_add(17);
    state.surface_time = state.surface_time.wrapping_add(17);
    state.ai_type = state.ai_type.wrapping_add(17);
    state.ai_mode = state.ai_mode.wrapping_add(17);
    state.ai_delay = state.ai_delay.wrapping_add(17);
    state.ai_variables = state.ai_variables.map(|value| value.wrapping_add(17));
    state.ai_length = state.ai_length.wrapping_add(17);
    state.weapon_drawn ^= 1;
    state.torch_timer = state.torch_timer.wrapping_add(17);
    state.extinguished_torch_timer = state.extinguished_torch_timer.wrapping_add(17);
    state.held_item = state.held_item.wrapping_add(17);
    state.motion_q8 = state.motion_q8.map(|value| value.wrapping_add(17));
    state.ledge_position_q8 = state.ledge_position_q8.map(|value| value.wrapping_add(17));
    state.hand_position_q8 = state.hand_position_q8.map(|value| value.wrapping_add(17));
    state.hand_angles = state.hand_angles.map(|value| value.wrapping_add(17));
    state.grip = state.grip.map(|value| value.wrapping_add(17));
    state.scabbard = state.scabbard.map(|value| value.wrapping_add(17));
    state.active ^= 1;
    state.hidden ^= 1;
    state.dead ^= 1;
    state.invisible ^= 1;
    state.message_index = state.message_index.wrapping_add(17);
    state.broadcast_index = state.broadcast_index.wrapping_add(17);
    state
}
