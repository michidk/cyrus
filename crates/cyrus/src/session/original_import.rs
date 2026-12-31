//! Native installed sources for complete original-session admission, prepared off-live.
use super::*;
use bevy::log;
use cyrus_assets::{animation::Animations, environment::Environment, script::Scripts};
use cyrus_game::preferences::Preferences;
use cyrus_script::{
    player::data::PlayerScene,
    script::{
        LogicalSessionRestoreInputs, OriginalSessionImport, OriginalWorldAllocations,
        WorldSnapshotSources, WorldSourceIdentity,
    },
};
use rgpre::import::savegame::{SaveModelAllocation, SaveModelAllocations, SaveSlot};
use std::collections::BTreeSet;

struct InstalledWorld {
    scripts: Scripts,
    animations: Animations,
    player: PlayerScene,
    environment: Environment,
    models: Vec<SaveModelAllocation>,
    walks: Vec<u32>,
    ropes: Vec<u32>,
    identity_prefix: std::cell::OnceCell<WorldSourceIdentity>,
    with_effects_identity: std::cell::OnceCell<String>,
    without_effects_identity: std::cell::OnceCell<String>,
}

pub(super) fn prepare(
    snapshot: RuntimeSessionSnapshot,
    slot: &SaveSlot,
    install: &GameInstall,
    preferences: &Preferences,
    generation: u64,
    bios_tick: u32,
) -> Result<PreparedLoad> {
    let started = std::time::Instant::now();
    let saved_ids = std::iter::once(&slot.game)
        .chain(slot.maps.values())
        .map(|game| game.metadata.world_id)
        .collect::<BTreeSet<_>>();
    let prior_ids = snapshot.world_ids().collect::<BTreeSet<_>>();
    let names = session_world_names(
        snapshot.current_world(),
        snapshot.current_scene_name(),
        prior_ids.union(&saved_ids).copied(),
    );
    let mut exporter = cyrus_assets::scene::SceneExportBatch::open(install)?;
    let worlds = prior_ids
        .union(&saved_ids)
        .map(|&id| {
            let world = InstalledWorld::load(id, &names[&id], install, &mut exporter)?;
            for saved in std::iter::once(&slot.game)
                .chain(slot.maps.values())
                .filter(|saved| saved.metadata.world_id == id)
            {
                let mut sections = saved
                    .sections
                    .iter()
                    .filter(|section| section.name == *b"SMCO");
                let section = sections
                    .next()
                    .with_context(|| format!("original import world {id}: SMCO absent"))?;
                ensure!(
                    sections.next().is_none(),
                    "original import world {id}: duplicate SMCO"
                );
                let owners = rgpre::import::savegame::parse_save_code_owners(&section.data)
                    .with_context(|| format!("original import world {id}: SMCO"))?;
                cyrus_script::script::original_save::OriginalCodeAllocation::bind(
                    &world.scripts,
                    &owners,
                )
                .with_context(|| format!("original import world {id}: saved code compatibility"))?;
            }
            Ok((id, world))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    log::debug!(
        "original import: decoded sources in {:?}",
        started.elapsed()
    );
    let prior_effects = snapshot.environmental_effect_worlds().collect();
    let prior = sources(&worlds, &prior_ids, &prior_effects)?;
    let original = sources(&worlds, &saved_ids, &saved_ids)?;
    for (id, world) in &worlds {
        log::debug!(
            "original import world {id}: identity views effects={} pool_free={}",
            world.with_effects_identity.get().is_some(),
            world.without_effects_identity.get().is_some()
        );
    }
    log::debug!(
        "original import: validated identities in {:?}",
        started.elapsed()
    );
    let channels = (0u8..16).map(|slot| (slot, slot)).collect();
    let allocations = saved_ids
        .iter()
        .map(|&id| {
            let world = &worlds[&id];
            (
                id,
                OriginalWorldAllocations {
                    models: &world.models,
                    walk_maps: &world.walks,
                    ropes: &world.ropes,
                    ambient_channels: &channels,
                },
            )
        })
        .collect();
    let cache = cyrus_config::cache_dir();
    cyrus_assets::hud_export::export_hud(install, cache)?;
    let hud = serde_json::from_slice(&std::fs::read(cache.join("hud/overlay.hud"))?)?;
    let admission = snapshot.prepare_original(
        LogicalSessionRestoreInputs {
            sources: &prior,
            last_generation: generation,
            hud: &hud,
            preferences,
            bios_tick,
        },
        OriginalSessionImport {
            slot,
            sources: &original,
            allocations: &allocations,
            hud: &hud,
            preferences,
        },
    )?;
    // Resource requests must use the complete replacement census, including saved
    // visited worlds and stopped original-load services, rather than the prior session.
    log::debug!(
        "original import: composed candidate in {:?}",
        started.elapsed()
    );
    let names = names
        .into_iter()
        .filter(|(id, _)| saved_ids.contains(id))
        .collect();
    drop(worlds);
    let mut prepared = prepare_assets(admission.snapshot().clone(), install, names, Some(hud))?;
    log::debug!("original import: staged assets in {:?}", started.elapsed());
    prepared.original = Some(admission);
    Ok(prepared)
}

fn sources<'a>(
    worlds: &'a BTreeMap<u32, InstalledWorld>,
    ids: &BTreeSet<u32>,
    effect_ids: &BTreeSet<u32>,
) -> Result<BTreeMap<u32, WorldSnapshotSources<'a>>> {
    ids.iter()
        .map(|&id| {
            let world = &worlds[&id];
            let mut source = WorldSnapshotSources {
                scripts: &world.scripts,
                animations: &world.animations,
                collision: &world.player.collision,
                player: Some(&world.player),
                effects: effect_ids
                    .contains(&id)
                    .then_some(world.environment.effects.as_ref())
                    .flatten(),
                identity_memo: None,
            };
            let memo = if source.effects.is_some() {
                &world.with_effects_identity
            } else {
                &world.without_effects_identity
            };
            let identity = if let Some(identity) = memo.get() {
                identity.clone()
            } else {
                if world.identity_prefix.get().is_none() {
                    let started = std::time::Instant::now();
                    let prefix = source.prepare_identity().with_context(|| {
                        format!("original import world {id}: installed base source identity")
                    })?;
                    ensure!(
                        world.identity_prefix.set(prefix).is_ok(),
                        "original import world {id}: base source identity initialized twice"
                    );
                    log::debug!(
                        "original import world {id}: base source identity in {:?}",
                        started.elapsed()
                    );
                }
                let identity = world
                    .identity_prefix
                    .get()
                    .context("original import base source identity absent")?
                    .with_effects(source.effects)
                    .with_context(|| {
                        format!("original import world {id}: installed source identity")
                    })?;
                ensure!(
                    memo.set(identity.clone()).is_ok(),
                    "original import world {id}: source identity initialized twice"
                );
                identity
            };
            source.identity_memo = Some(identity);
            Ok((id, source))
        })
        .collect()
}

impl InstalledWorld {
    fn load(
        id: u32,
        name: &str,
        install: &GameInstall,
        exporter: &mut cyrus_assets::scene::SceneExportBatch,
    ) -> Result<Self> {
        let started = std::time::Instant::now();
        ensure!(
            cyrus_assets::scene::world_index(install, name)? == id,
            "original import world {id}: installed scene {name:?} identity differs"
        );
        let cache = cyrus_config::cache_dir();
        let prepared =
            exporter.export_sources(name, &cache.join(format!("{name}.glb")), &|_, _, stage| {
                log::debug!(
                    "original import world {id}: {stage} at {:?}",
                    started.elapsed()
                );
            })?;
        let scripts = prepared.scripts;
        let animations = prepared.animations;
        let player = PlayerScene::from_data(prepared.player)
            .with_context(|| format!("original import world {id} installed player"))?;
        let environment = prepared.environment;
        log::debug!(
            "original import world {id}: decoded at {:?}",
            started.elapsed()
        );
        let models = model_allocations(id, install, &animations)?;
        let walks = (0..animations.metadata["walk_node_maps"]
            .as_array()
            .context("original import installed walk maps absent")?
            .len())
            .map(|index| index as u32)
            .collect();
        let ropes = (1..=animations.metadata["ropes"].as_array().map_or(0, Vec::len))
            .map(|index| index as u32)
            .collect();
        Ok(Self {
            scripts,
            animations,
            player,
            environment,
            models,
            walks,
            ropes,
            identity_prefix: std::cell::OnceCell::new(),
            with_effects_identity: std::cell::OnceCell::new(),
            without_effects_identity: std::cell::OnceCell::new(),
        })
    }
}

fn model_allocations(
    id: u32,
    install: &GameInstall,
    animations: &Animations,
) -> Result<Vec<SaveModelAllocation>> {
    let worlds = cyrus_assets::scene::read_worlds(install)?;
    let entry = worlds
        .entries
        .iter()
        .find(|entry| entry.index == id)
        .with_context(|| format!("original import world {id}: installed selection absent"))?;
    let filename = entry
        .map
        .rsplit(['/', '\\'])
        .next()
        .context("empty installed map name")?;
    let path = cyrus_assets::scene::find_file(&install.root.join("maps"), filename)
        .with_context(|| format!("original import world {id}: installed map {filename} absent"))?;
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path)?)?;
    let allocations = SaveModelAllocations::from_world(&map, &["CYRUS", "GREMLIN"], |source| {
        let file = source.rsplit(['/', '\\']).next().unwrap_or(source);
        let key = file
            .rsplit_once('.')
            .map_or(file, |(stem, _)| stem)
            .to_ascii_uppercase();
        let geometry = animations.models.get(&key).ok_or_else(|| {
            rgpre::error::Error::Parse(format!("installed geometry {key} missing for world {id}"))
        })?;
        Ok((key, geometry.positions.len()))
    })?;
    Ok(allocations.entries().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_original_sources_memoize_each_exact_source_view() -> Result<()> {
        let Some(root) = std::env::var_os("REDGUARD_ORIGINAL_SAVE_INSTALL")
            .or_else(|| std::env::var_os("REDGUARD_DIR"))
        else {
            eprintln!("SKIP original source identities: no install supplied");
            return Ok(());
        };
        let install = GameInstall::locate(Some(Path::new(&root)))?;
        let mut exporter = cyrus_assets::scene::SceneExportBatch::open(&install)?;
        for name in ["START", "DRINT"] {
            let id = cyrus_assets::scene::world_index(&install, name)?;
            let worlds =
                BTreeMap::from([(id, InstalledWorld::load(id, name, &install, &mut exporter)?)]);
            let cache = cyrus_config::cache_dir();
            let legacy_scripts: Scripts =
                serde_json::from_slice(&std::fs::read(cache.join(format!("{name}.scripts")))?)?;
            let legacy_animations: Animations =
                serde_json::from_slice(&std::fs::read(cache.join(format!("{name}.animations")))?)?;
            let legacy_player =
                PlayerScene::decode(&std::fs::read(cache.join(format!("{name}.player")))?)?;
            let legacy_environment: Environment =
                serde_json::from_slice(&std::fs::read(cache.join(format!("{name}.environment")))?)?;
            let ids = BTreeSet::from([id]);
            assert!(worlds[&id].identity_prefix.get().is_none());
            for effects in [BTreeSet::new(), ids.clone()] {
                let started = std::time::Instant::now();
                let mut prepared = sources(&worlds, &ids, &effects)?;
                let prepared_elapsed = started.elapsed();
                let source = prepared.get_mut(&id).context("prepared source absent")?;
                let identity = source
                    .identity_memo
                    .take()
                    .context("identity not memoized")?;
                let started = std::time::Instant::now();
                assert_eq!(identity, source.identity()?);
                eprintln!(
                    "source identity world={name} effects={} prepared={prepared_elapsed:?} uncached={:?}",
                    source.effects.is_some(),
                    started.elapsed()
                );
                let player_identity = legacy_player.source_identity.as_deref();
                let mut legacy = blake3::Hasher::new();
                legacy.update(&serde_json::to_vec(&(
                    &legacy_scripts,
                    &legacy_animations,
                    &legacy_player.collision,
                    player_identity,
                ))?);
                if let Some(effects) = source.effects {
                    let legacy_effects = legacy_environment.effects.as_ref().unwrap();
                    assert_eq!(
                        serde_json::to_vec(effects)?,
                        serde_json::to_vec(legacy_effects)?
                    );
                    legacy.update(&serde_json::to_vec(legacy_effects)?);
                }
                assert_eq!(identity, legacy.finalize().to_hex().to_string());
                let owner = &worlds[&id];
                let prefix = owner
                    .identity_prefix
                    .get()
                    .context("base identity absent")?;
                let memo = if source.effects.is_some() {
                    &owner.with_effects_identity
                } else {
                    &owner.without_effects_identity
                };
                assert_eq!(memo.get(), Some(&identity));
                let repeated = sources(&worlds, &ids, &effects)?;
                assert_eq!(repeated[&id].identity_memo.as_ref(), Some(&identity));
                assert!(std::ptr::eq(prefix, owner.identity_prefix.get().unwrap()));
            }
        }
        Ok(())
    }
}
