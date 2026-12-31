//! Public runtime admission of installed original continuations.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result, ensure};
use bevy::prelude::{
    App, AssetApp, AssetPlugin, AssetServer, Assets, AudioSource, IntoScheduleConfigs,
    MinimalPlugins, Name, State, Transform, Visibility,
};
use cyrus_assets::{animation::Animations, hud::HudAsset, install::GameInstall, script::Scripts};
use cyrus_audio::sound::{Panned, RestoredDialogueAssets, SoundPlugin, dialogue::DialogueClip};
use cyrus_game::{
    preferences::{PreferenceKey, PreferenceStore, Preferences},
    random::EngineRandom,
};
use cyrus_script::{
    player::{
        Player, data::PlayerScene, input::PlayerToggles, placement::*, runtime::PlayerRuntime,
    },
    script::*,
};
use cyrus_session::*;
use rgpre::import::savegame::{SaveGame, SaveSlot, load_save_slot};
use std::{collections::BTreeMap, path::Path};
#[path = "original_runtime_support/mod.rs"]
mod original_runtime_support;
use original_runtime_support::*;

struct NoWrites;
impl PreferenceStore for NoWrites {
    fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
        Ok(None)
    }
    fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
        anyhow::bail!("import wrote preferences")
    }
}

#[test]
fn retained_runtime_import_preserves_late_rejection_and_reaches_first_service_update() -> Result<()>
{
    let (Some(root), Some(slots)) = (
        std::env::var_os("REDGUARD_DIR"),
        std::env::var_os("REDGUARD_ORIGINAL_SAVE_DIR"),
    ) else {
        eprintln!("SKIP retained runtime admission: install and slots not supplied");
        return Ok(());
    };
    let install = GameInstall::locate(Some(Path::new(&root)))?;
    let files = cyrus_assets::native::Files::open(&install)?;
    let exported = cyrus_assets::game::prepare(&files, "hud/overlay.hud")?;
    let hud: HudAsset = serde_json::from_slice(&exported["hud/overlay.hud"])?;
    let preferences = Preferences::new(NoWrites);
    let mut paths = std::fs::read_dir(slots)?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|entry| entry.path());
    ensure!(!paths.is_empty(), "retained slots absent");
    for path in paths {
        if path.path().is_dir() {
            let slot = load_save_slot(path.path())?;
            verify_slot(&slot, &files, &install, &hud, &preferences).with_context(|| {
                format!(
                    "retained world {} runtime admission",
                    slot.game.metadata.world_id
                )
            })?;
        }
    }
    Ok(())
}
#[test]
fn original_runtime_admits_saved_alternate_player_selection() -> Result<()> {
    let (Some(root), Some(slots)) = (
        std::env::var_os("REDGUARD_DIR"),
        std::env::var_os("REDGUARD_ORIGINAL_SAVE_DIR"),
    ) else {
        eprintln!("SKIP alternate-player runtime admission: install and slots not supplied");
        return Ok(());
    };
    let install = GameInstall::locate(Some(Path::new(&root)))?;
    let files = cyrus_assets::native::Files::open(&install)?;
    let exported = cyrus_assets::game::prepare(&files, "hud/overlay.hud")?;
    let hud: HudAsset = serde_json::from_slice(&exported["hud/overlay.hud"])?;
    let preferences = Preferences::new(NoWrites);
    let mut paths = std::fs::read_dir(slots)?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|entry| entry.path());
    let path = paths
        .iter()
        .find(|entry| entry.path().join("SAVEGAME.SAV").is_file())
        .context("original alternate-player fixture absent")?;
    let mut slot = load_save_slot(path.path())?;
    let globals = slot
        .game
        .sections
        .iter_mut()
        .find(|section| section.name == *b"SVG2")
        .context("original session globals absent")?;
    let mut saved = rgpre::import::savegame::SaveSessionGlobals::parse(&globals.data)?;
    saved.selected_player_switch = 1;
    globals.data = saved.encode();
    verify_slot(&slot, &files, &install, &hud, &preferences)
}

#[test]
fn synthetic_retained_world_composes_repeated_created_records() -> Result<()> {
    use rgpre::import::savegame::{SaveActorBinding, encode_save_objects, parse_save_objects};
    let (Some(root), Some(slots)) = (
        std::env::var_os("REDGUARD_DIR"),
        std::env::var_os("REDGUARD_ORIGINAL_SAVE_DIR"),
    ) else {
        eprintln!("SKIP repeated created world composition: install and slots not supplied");
        return Ok(());
    };
    let install = GameInstall::locate(Some(Path::new(&root)))?;
    let files = cyrus_assets::native::Files::open(&install)?;
    let mut paths = std::fs::read_dir(slots)?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|entry| entry.path());
    let mut retained = None;
    for path in paths {
        if !path.path().is_dir() {
            continue;
        }
        let slot = load_save_slot(path.path())?;
        for game in slot.maps.values() {
            let globals = slot
                .game
                .sections
                .iter()
                .find(|section| section.name == *b"SVG2")
                .context("session globals absent")?
                .data
                .clone();
            let mut game = game.clone();
            let section = game
                .sections
                .iter_mut()
                .find(|section| section.name == *b"SMOB")
                .context("retained object section absent")?;
            let mut objects = parse_save_objects(&section.data)?;
            if let Some(mut created) = objects.iter().find(|object| object.object_id == 0).cloned()
                && retained.is_none()
            {
                let state = created.actor_state()?;
                let mut spatial = state.spatial;
                spatial.position_q8[1] = spatial.position_q8[1]
                    .checked_add(1)
                    .context("synthetic creation position overflow")?;
                created.replace_spatial_model(
                    SaveActorBinding {
                        object_id: 0,
                        runtime_identifier: created.runtime_identifier(),
                    },
                    spatial,
                    state.model_transform,
                )?;
                objects.push(created);
                section.data = encode_save_objects(&objects)?;
                retained = Some((game, globals, objects));
                break;
            }
        }
        if retained.is_some() {
            break;
        }
    }
    let (game, globals, objects) =
        retained.context("synthetic fixture needs a retained created record")?;
    let slot = SaveSlot {
        game,
        maps: BTreeMap::new(),
        logbook: None,
    };
    let installed = InstalledSources::load(&slot, &files, &install)?;
    let sources = installed.sources();
    let allocations = installed.allocations();
    let id = slot.game.metadata.world_id;
    let source = &sources[&id];
    let mut world = ScriptWorld::prepare(source.scripts, 20)?;
    world.prepare_spatial()?;
    world.prepare_markers(source.animations)?;
    world.prepare_navigation(source.animations)?;
    world.prepare_ropes(source.animations)?;
    world.prepare_model_resources(
        source.animations,
        source
            .player
            .context("player source absent")?
            .actor_collision
            .as_ref()
            .context("model resources absent")?,
    )?;
    for index in 0..world.actors().len() {
        if matches!(
            world.actors()[index].source,
            ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
        ) {
            world.prepare_player_model_resources(world.id(index)?, source.animations)?;
        }
    }
    let world = world
        .with_original_world(&slot.game, source, allocations[&id], &globals)
        .context("synthetic repeated identity-zero retained world composition")?;
    let created = world
        .actors()
        .iter()
        .enumerate()
        .filter(|(_, actor)| matches!(actor.source, ScriptActorSource::RestoredCreated(_)))
        .collect::<Vec<_>>();
    let records = objects
        .iter()
        .filter(|object| object.object_id == 0)
        .collect::<Vec<_>>();
    assert_eq!(created.len(), records.len());
    ensure!(
        created.len() >= 2,
        "fixture did not repeat a created record"
    );
    for ((index, actor), record) in created.iter().zip(records) {
        assert_eq!(
            actor.runtime_identifier.unwrap() as u16,
            record.runtime_identifier()
        );
        assert_eq!(
            world.spatial(world.id(*index)?)?.local.position,
            record.actor_state()?.spatial.position_q8
        );
    }
    Ok(())
}

fn verify_slot(
    slot: &SaveSlot,
    files: &cyrus_assets::native::Files,
    install: &GameInstall,
    hud: &HudAsset,
    preferences: &Preferences,
) -> Result<()> {
    let installed = InstalledSources::load(slot, files, install)?;
    let sources = installed.sources();
    let allocations = installed.allocations();
    let id = slot.game.metadata.world_id;
    let HostFixture {
        mut app,
        scene,
        animation,
        loaded_worlds,
    } = prepare_host(
        installed.prior(id)?,
        &sources,
        &installed.player_bytes,
        hud,
        preferences,
        id,
    )?;
    let snapshot = RuntimeSessionSnapshot::capture(app.world(), &sources, hud)?;
    let prepare = |snapshot: RuntimeSessionSnapshot| {
        snapshot.prepare_original(
            LogicalSessionRestoreInputs {
                sources: &sources,
                last_generation: 20,
                hud,
                preferences,
                bios_tick: 100,
            },
            OriginalSessionImport {
                slot,
                sources: &sources,
                allocations: &allocations,
                hud,
                preferences,
            },
        )
    };
    assert_actor_owner_census(&snapshot, &prepare)?;
    let admission = prepare(snapshot.clone())?;
    let retained =
        SessionWorldAssets::from_loaded(admission.snapshot(), loaded_worlds, BTreeMap::new())?;
    AdmissionCompletion {
        sources: &sources,
        hud,
        preferences,
        scene: &scene,
        animation: &animation,
        retained: &retained,
    }
    .verify(&mut app, snapshot, prepare)?;
    let globals = slot
        .game
        .sections
        .iter()
        .find(|section| section.name == *b"SVG2")
        .context("original session globals absent")?;
    let saved = rgpre::import::savegame::SaveSessionGlobals::parse(&globals.data)?;
    let expected = if saved.selected_player_switch == 0 {
        "CYRUS"
    } else {
        "GREMLIN"
    };
    let current = app
        .world()
        .resource::<ScriptActors>()
        .current
        .as_ref()
        .context("published current world absent")?;
    let selected = current
        .selected_player()
        .context("published selected player absent")?;
    assert_eq!(current.actors()[selected.index].name(), expected);
    assert_imported_clock(&mut app, slot)
}

fn assert_actor_owner_census(
    snapshot: &RuntimeSessionSnapshot,
    prepare: &impl Fn(RuntimeSessionSnapshot) -> Result<OriginalRuntimeAdmission>,
) -> Result<()> {
    // Native presentation binds meshes and player roles, but the logical camera
    // has a separate view owner and no ScriptBinding.
    assert!(
        snapshot
            .entity_bindings()
            .iter()
            .all(|binding| binding.name() != "CAMERA")
    );
    let mut missing_owner = serde_json::to_value(snapshot)?;
    let bindings = missing_owner["entity_bindings"].as_array_mut().unwrap();
    let removed = bindings.remove(0);
    let error = prepare(serde_json::from_value(missing_owner)?)
        .err()
        .context("missing actor presentation owner admitted")?;
    ensure!(
        error
            .to_string()
            .contains(removed["name"].as_str().unwrap()),
        "missing actor owner rejected for another reason: {error:#}"
    );
    Ok(())
}

fn assert_imported_clock(app: &mut App, slot: &SaveSlot) -> Result<()> {
    let section = slot
        .game
        .sections
        .iter()
        .find(|section| section.name == *b"SVGV")
        .context("saved clock section absent")?;
    let saved = rgpre::import::savegame::parse_save_clock(&section.data)?;
    let mut expected = cyrus_script::clock::SimulationClock::from_original(&saved, 100)?;
    let mut clock = app
        .world_mut()
        .resource_mut::<cyrus_script::clock::SimulationClock>();
    assert_eq!(
        serde_json::to_value(clock.snapshot())?,
        serde_json::to_value(expected.snapshot())?,
        "book import must preserve saved clock continuation without entering a new world loop"
    );
    let step = clock.advance_recorded(100, saved.next_scale)?;
    assert_eq!(step, expected.advance_recorded(100, saved.next_scale)?);
    assert_eq!(
        serde_json::to_value(clock.snapshot())?,
        serde_json::to_value(expected.snapshot())?,
        "first explicit clock update differs after public book admission"
    );
    Ok(())
}
