//! Typed native actor restoration against an explicitly supplied original save.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use rgpre::import::savegame::{load_save_slot, parse_save_objects};

#[test]
fn changed_pending_animation_requests_roundtrip_without_other_record_changes() -> Result<()> {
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
    let files = cyrus_assets::native::Files::open(&install)?;
    let prepared = cyrus_assets::game::prepare(&files, &format!("{}.scripts", entry.index))?;
    let animations: cyrus_assets::animation::Animations =
        serde_json::from_slice(&prepared[&format!("{}.animations", entry.index)])?;
    let allocations = installed_model_allocations(&slot.game, &animations, &install)?;
    let animated: Vec<_> = bindings
        .iter()
        .copied()
        .filter(|(_, object)| object.animation_header.is_some())
        .collect();
    ensure!(!animated.is_empty(), "authentic playback owners absent");
    ensure!(
        world.encode_original_animation_requests(&animated).is_err(),
        "missing native playback synthesized"
    );
    let mut changed = Vec::new();
    for (_, object) in &animated {
        let mut record = (**object).clone();
        let saved = rgpre::import::savegame::SaveAnimationPlayback::from(
            record.animation_header.as_ref().unwrap(),
        );
        let next = if saved.current == -1 {
            record.pose().default_group
        } else {
            saved.current
        };
        record.replace_animation_request(
            rgpre::import::savegame::SaveActorBinding {
                object_id: record.object_id,
                runtime_identifier: record.runtime_identifier(),
            },
            rgpre::import::savegame::SaveAnimationRequest {
                next,
                next_speed: saved.next_speed ^ 255,
            },
        )?;
        changed.push(record);
    }
    let changed_bindings: Vec<_> = animated
        .iter()
        .zip(&changed)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_bound_animations(&changed_bindings, &allocations, &animations)?;
    let encoded = world.encode_original_animation_requests(&animated)?;
    let decoded = parse_save_objects(&encoded)?;
    ensure!(
        decoded == changed,
        "current native request replaced with original pending state or unrelated record changed"
    );
    // Reimport the packed records through the public native binding path.
    let decoded_bindings: Vec<_> = animated
        .iter()
        .zip(&decoded)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_bound_animations(&decoded_bindings, &allocations, &animations)?;
    ensure!(
        world.encode_original_animation_requests(&animated)? == encoded,
        "packed native reimport differs"
    );
    // Clearing a request retains its independent current speed byte.
    for record in &mut changed {
        let saved = rgpre::import::savegame::SaveAnimationPlayback::from(
            record.animation_header.as_ref().unwrap(),
        );
        record.replace_animation_request(
            rgpre::import::savegame::SaveActorBinding {
                object_id: record.object_id,
                runtime_identifier: record.runtime_identifier(),
            },
            rgpre::import::savegame::SaveAnimationRequest {
                next: -1,
                next_speed: saved.next_speed,
            },
        )?;
    }
    let cleared: Vec<_> = animated
        .iter()
        .zip(&changed)
        .map(|((id, _), object)| (*id, object))
        .collect();
    world.restore_original_bound_animations(&cleared, &allocations, &animations)?;
    let before = world.encode_original_animation_requests(&animated)?;
    ensure!(
        parse_save_objects(&before)? == changed,
        "cleared pending request lost independent speed"
    );
    let mut duplicate = animated.clone();
    duplicate.push(animated[0]);
    ensure!(
        world
            .encode_original_animation_requests(&duplicate)
            .is_err(),
        "ambiguous owner accepted"
    );
    let foreign_world = ScriptWorld::prepare(&scripts, 102)?;
    let stale = foreign_world.id(animated[0].0.index)?;
    ensure!(
        world
            .encode_original_animation_requests(&[(stale, animated[0].1)])
            .is_err(),
        "stale receiver accepted"
    );
    let mut bad = animated[0].1.clone();
    bad.object_id = i32::MAX;
    ensure!(
        world
            .encode_original_animation_requests(&[(animated[0].0, &bad)])
            .is_err(),
        "foreign owner accepted"
    );
    bad = animated[0].1.clone();
    bad.animation_header = None;
    ensure!(
        world
            .encode_original_animation_requests(&[(animated[0].0, &bad)])
            .is_err(),
        "malformed playback framing accepted"
    );
    // A packed signed group is structurally representable but must belong to
    // this installed receiver before it can become supported native state.
    let (id, object) = animated[0];
    let groups = animations.actor(world.actors()[id.index].name())?["animation_groups"]
        .as_array()
        .context("installed animation groups absent")?;
    let missing = (0..=i16::MAX)
        .find(|index| {
            !groups
                .iter()
                .any(|group| group["group_index"].as_u64() == Some(*index as u64))
        })
        .context("no absent installed group for negative control")?;
    let mut unsupported = object.clone();
    unsupported.replace_animation_request(
        rgpre::import::savegame::SaveActorBinding {
            object_id: object.object_id,
            runtime_identifier: object.runtime_identifier(),
        },
        rgpre::import::savegame::SaveAnimationRequest {
            next: missing,
            next_speed: 123,
        },
    )?;
    ensure!(
        world
            .restore_original_bound_animations(&[(id, &unsupported)], &allocations, &animations)
            .is_err(),
        "foreign installed pending group admitted"
    );
    ensure!(
        world.encode_original_animation_requests(&animated)? == before,
        "failed export mutated native state"
    );
    eprintln!(
        "world {} changed animation requests {} owners, no required skips",
        entry.index,
        animated.len()
    );
    Ok(())
}

fn installed_model_allocations(
    game: &rgpre::import::savegame::SaveGame,
    animations: &cyrus_assets::animation::Animations,
    install: &cyrus_assets::install::GameInstall,
) -> Result<Vec<rgpre::import::savegame::SaveModelAllocation>> {
    let worlds = cyrus_assets::scene::read_worlds(install)?;
    let entry = worlds
        .entries
        .iter()
        .find(|entry| entry.index == game.metadata.world_id)
        .context("saved world not installed")?;
    let filename = entry
        .map
        .rsplit(['/', '\\'])
        .next()
        .context("empty map name")?;
    let path = cyrus_assets::scene::find_file(&install.root.join("maps"), filename)
        .context("installed map absent")?;
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path)?)?;
    let allocations = rgpre::import::savegame::SaveModelAllocations::from_world(
        &map,
        &["CYRUS", "GREMLIN"],
        |source| {
            let file = source.rsplit(['/', '\\']).next().unwrap_or(source);
            let key = file
                .rsplit_once('.')
                .map_or(file, |(stem, _)| stem)
                .to_ascii_uppercase();
            let geometry = animations.models.get(&key).ok_or_else(|| {
                rgpre::error::Error::Parse(format!("installed geometry {key} missing"))
            })?;
            Ok((key, geometry.positions.len()))
        },
    )?;
    Ok(allocations.entries().to_vec())
}
