//! Game asset preparation from the same read-only byte source on native and browser targets.
use crate::{preparation::Output, source::ReadAssets};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, path::Path};

/// Debug world IDs paired with their installed map names, preserving palette variants.
pub fn world_options(source: &dyn ReadAssets) -> Result<Vec<[String; 2]>> {
    let ini = crate::preparation::text(source, "WORLD.INI")?;
    world_options_from_ini(rgpre::import::world_ini::WorldIni::parse(&ini))
}

pub(crate) fn world_options_from_ini(
    worlds: rgpre::import::world_ini::WorldIni,
) -> Result<Vec<[String; 2]>> {
    worlds
        .entries
        .into_iter()
        .map(|entry| {
            let filename = entry
                .map
                .rsplit(['/', '\\'])
                .next()
                .context("empty map filename")?;
            let stem = Path::new(filename)
                .file_stem()
                .and_then(|s| s.to_str())
                .with_context(|| format!("world {}: invalid map {}", entry.index, entry.map))?;
            Ok([entry.index.to_string(), stem.to_ascii_uppercase()])
        })
        .collect()
}

/// Fresh logical source records retained from the complete world export.
/// Generated media remain in the output destination. These records are
/// request-owned, not a cache of a previous installation scan.
pub struct SceneSources {
    /// Script programs and installed world settings written to the scripts sidecar.
    pub scripts: crate::script::Scripts,
    /// Validated model frames and metadata written to the animations sidecar.
    pub animations: crate::animation::Animations,
    /// Validated player inputs and collision geometry written to the player sidecar.
    pub player: crate::player::SceneData,
    /// Installed environment and effects written to the environment sidecar.
    pub environment: crate::environment::Environment,
}

pub(crate) fn scene(
    source: &dyn ReadAssets,
    name: &str,
    out: &Path,
    output: &mut dyn Output,
) -> Result<SceneSources> {
    scene_with_model_cache(source, name, out, output, None)
}

pub(crate) fn scene_with_model_cache(
    source: &dyn ReadAssets,
    name: &str,
    out: &Path,
    output: &mut dyn Output,
    models: Option<&mut crate::player_export::models::ActorModelCache>,
) -> Result<SceneSources> {
    source.progress(0, 6, "World geometry");
    let mut world = crate::runtime::geometry::world(source, name)?;
    let entry = &world.entry;
    source.progress(1, 6, "Animations");
    let prepared = crate::animation_export::prepare(
        &world.rgm,
        &world.models,
        &world.registry,
        entry.index,
        source,
        out,
        output,
    )?;
    source.progress(2, 6, "Actor models");
    let radii = crate::player_export::models::prepare(
        &world.rgm,
        &world.models,
        &world.registry,
        &world.palette,
        &mut world.textures,
        out,
        output,
        &prepared.weapons,
        models,
    )?;
    crate::runtime::geometry::report_textures(source, &world.textures);
    source.progress(3, 6, "Environment");
    let environment = crate::environment_export::prepare(
        source,
        entry,
        world.terrain.as_deref(),
        &world.rgm,
        &world.palette,
        out,
        output,
    )?;
    source.progress(4, 6, "Player inputs");
    let player = crate::player_export::prepare(source, &world, &radii, out, output)?;
    source.progress(5, 6, "Scene file");
    output.publish(out, &world.glb)?;
    source.progress(6, 6, "World ready");
    Ok(SceneSources {
        scripts: prepared.scripts,
        animations: prepared.animations,
        player,
        environment,
    })
}

/// Prepare the group owning a requested cache path. All returned paths stay cache-relative.
pub fn prepare(source: &dyn ReadAssets, path: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    crate::validate_path(path)?;
    let mut files = BTreeMap::new();
    let output: &mut dyn Output = &mut files;
    match path.split('/').next().unwrap_or_default() {
        "cursor" => output.publish(
            Path::new(crate::cursor::ASSET_PATH),
            &serde_json::to_vec(&crate::cursor::prepare(source)?)?,
        )?,
        "console" => {
            let installed = source
                .manifest()
                .find("REDGUARD.CPF")
                .map(|file| source.read(&file.path))
                .transpose()?;
            output.publish(
                Path::new("console/startup.json"),
                &serde_json::to_vec(&installed)?,
            )?;
            crate::console::prepare(source, output)?;
        }
        "cheats" => output.publish(
            Path::new("cheats/startup.json"),
            &serde_json::to_vec(&crate::cheats::prepare(source)?)?,
        )?,
        "startup" if path == "startup/entry.json" => output.publish(
            Path::new(path),
            &serde_json::to_vec(&crate::startup::startup_policy(source)?)?,
        )?,
        "startup" => crate::startup::prepare_startup(source, output)?,
        "menu" => crate::startup::prepare_menu(source, output)?,
        "loading" => crate::loading_artwork::prepare(source, path, output)?,
        "logbook" => crate::logbook::prepare(source, output)?,
        "overlay" => crate::overlay::prepare(source, path, output)?,
        "hud" => crate::hud_export::prepare(source, output)?,
        "sounds" => crate::sound_export::prepare(source, output)?,
        "dialogue" => crate::sound::dialogue::export::prepare(source, path, output)?,
        "music" => crate::music::prepare_track(source, path, output)?,
        _ => {
            let file = Path::new(path);
            let scene_path = if file.parent() == Some(Path::new("")) {
                file.with_extension("glb")
            } else {
                let parent = file.parent().context("invalid game cache path")?;
                anyhow::ensure!(
                    parent.extension().is_some_and(|ext| ext == "player-models")
                        && parent.parent() == Some(Path::new("")),
                    "unsupported game cache path {path}"
                );
                parent.with_extension("glb")
            };
            let name = scene_path
                .file_stem()
                .and_then(|s| s.to_str())
                .context("invalid scene cache path")?;
            scene(source, name, &scene_path, output)?;
        }
    }
    anyhow::ensure!(
        files.contains_key(path),
        "game preparation did not produce {path}"
    );
    Ok(files)
}

#[cfg(test)]
mod tests {
    #[test]
    fn debug_world_labels_preserve_shared_map_identities() {
        let worlds = rgpre::import::world_ini::WorldIni::parse(
            "world_map[1]=MAPS\\island.rgm\nworld_palette[1]=3DART\\day.COL\nworld_map[27]=MAPS\\island.rgm\nworld_palette[27]=3DART\\night.COL\n",
        );
        assert_eq!(
            super::world_options_from_ini(worlds).unwrap(),
            [
                ["1".to_owned(), "ISLAND".to_owned()],
                ["27".to_owned(), "ISLAND".to_owned()]
            ]
        );
    }
}
