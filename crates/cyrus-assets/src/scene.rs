//! Native scene export and installed world selection.
use crate::install::GameInstall;
pub use crate::native::geometry::resolve_world;
use log::info;
use rgpre::import::world_ini::{self, WorldIni};
use std::path::{Path, PathBuf};

/// WLD scenes (outdoor) get terrain plus their RGM placements; indoor scenes are RGM only.
pub fn export_scene(install: &GameInstall, name: &str, out: &Path) -> anyhow::Result<()> {
    export_scene_reporting(install, name, out, &|_, _, _| {})
}

/// Preparation stages in order; `progress(done, total, stage)` precedes each one.
pub const SCENE_STAGES: [&str; 6] = [
    "World geometry",
    "Animations",
    "Player models",
    "Environment",
    "Player inputs",
    "Scene file",
];

pub fn export_scene_reporting(
    install: &GameInstall,
    name: &str,
    out: &Path,
    progress: &dyn Fn(usize, usize, &str),
) -> anyhow::Result<()> {
    export_scene_observing(install, name, out, progress, &|_| {})
}

/// The normal export pipeline with a read-only observer for retained fallback diagnostics.
pub fn export_scene_observing(
    install: &GameInstall,
    name: &str,
    out: &Path,
    progress: &dyn Fn(usize, usize, &str),
    diagnostic: &dyn Fn(crate::source::PreparationDiagnostic),
) -> anyhow::Result<()> {
    export_scene_sources_observing(install, name, out, progress, diagnostic).map(|_| ())
}

/// Export every world asset freshly and retain the logical source records already
/// prepared in this request, avoiding a disk/JSON round-trip for native admission.
/// Export, validation, progress and publication failures are not bypassed.
pub fn export_scene_sources_reporting(
    install: &GameInstall,
    name: &str,
    out: &Path,
    progress: &dyn Fn(usize, usize, &str),
) -> anyhow::Result<crate::game::SceneSources> {
    let mut sources = export_scene_sources_observing(install, name, out, progress, &|_| {})?;
    sources.animations.metadata = decode_exported_metadata(&sources.animations.metadata)?;
    sources.player.definition = decode_exported_metadata(&sources.player.definition)?;
    Ok(sources)
}

fn decode_exported_metadata(value: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    Ok(serde_json::from_slice(&serde_json::to_vec(value)?)?)
}

/// A fresh read-only source scan and bounded actor-media reuse for one multi-world request.
/// Logical records are prepared afresh and every output is published for each world.
/// Drop the batch when the request ends; sources must remain unchanged during its lifetime.
pub struct SceneExportBatch {
    files: crate::native::Files,
    models: crate::player_export::models::ActorModelCache,
}

impl SceneExportBatch {
    /// Capture the source manifest for one request against an unchanged installation.
    pub fn open(install: &GameInstall) -> anyhow::Result<Self> {
        Ok(Self {
            files: crate::native::Files::scan(install, false)?,
            models: Default::default(),
        })
    }

    /// Run the complete export, retaining the same decoded logical records as a single export.
    pub fn export_sources(
        &mut self,
        name: &str,
        out: &Path,
        progress: &dyn Fn(usize, usize, &str),
    ) -> anyhow::Result<crate::game::SceneSources> {
        let mut sources = export_from_files(
            &self.files,
            name,
            out,
            progress,
            &|_| {},
            Some(&mut self.models),
        )?;
        sources.animations.metadata = decode_exported_metadata(&sources.animations.metadata)?;
        sources.player.definition = decode_exported_metadata(&sources.player.definition)?;
        Ok(sources)
    }
}

fn export_scene_sources_observing(
    install: &GameInstall,
    name: &str,
    out: &Path,
    progress: &dyn Fn(usize, usize, &str),
    diagnostic: &dyn Fn(crate::source::PreparationDiagnostic),
) -> anyhow::Result<crate::game::SceneSources> {
    let files = crate::native::Files::scan(install, false)?;
    export_from_files(&files, name, out, progress, diagnostic, None)
}

fn export_from_files(
    files: &crate::native::Files,
    name: &str,
    out: &Path,
    progress: &dyn Fn(usize, usize, &str),
    diagnostic: &dyn Fn(crate::source::PreparationDiagnostic),
    models: Option<&mut crate::player_export::models::ActorModelCache>,
) -> anyhow::Result<crate::game::SceneSources> {
    struct Reporting<'a> {
        files: &'a crate::native::Files,
        progress: &'a dyn Fn(usize, usize, &str),
        diagnostic: &'a dyn Fn(crate::source::PreparationDiagnostic),
    }
    impl crate::source::ReadAssets for Reporting<'_> {
        fn diagnostic(&self, value: crate::source::PreparationDiagnostic) {
            (self.diagnostic)(value);
        }
        fn manifest(&self) -> &crate::source::Manifest {
            self.files.manifest()
        }
        fn read_range(&self, path: &str, start: u64, length: usize) -> anyhow::Result<Vec<u8>> {
            self.files.read_range(path, start, length)
        }
        fn progress(&self, done: usize, total: usize, stage: &str) {
            (self.progress)(done, total, stage);
        }
    }
    let source = Reporting {
        files,
        progress,
        diagnostic,
    };
    let filename = Path::new(
        out.file_name()
            .ok_or_else(|| anyhow::anyhow!("scene output has no filename"))?,
    );
    let sources = crate::game::scene_with_model_cache(
        &source,
        name,
        filename,
        &mut crate::preparation::DiskOutput(out.parent().unwrap_or(Path::new("."))),
        models,
    )?;
    info!("scene {name}: exported to {}", out.display());
    Ok(sources)
}

#[cfg(test)]
mod source_tests {
    #[test]
    fn batch_actor_media_matches_fresh_exports_and_reuses_identical_inputs() -> anyhow::Result<()> {
        let Ok(install) = crate::install::GameInstall::locate(None) else {
            eprintln!("skipped: no install (batch actor export equivalence)");
            return Ok(());
        };
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let scratch = Scratch(std::env::temp_dir().join(format!(
            "cyrus-batch-actors-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        )));
        let expected = scratch.0.join("expected");
        let first = scratch.0.join("first");
        let second = scratch.0.join("second");
        let third = scratch.0.join("third");
        for path in [&expected, &first, &second, &third] {
            std::fs::create_dir_all(path)?;
        }
        let baseline = super::export_scene_sources_reporting(
            &install,
            "DRINT",
            &expected.join("world.glb"),
            &|_, _, _| {},
        )?;
        let mut batch = super::SceneExportBatch::open(&install)?;
        batch.export_sources("START", &first.join("world.glb"), &|_, _, _| {})?;
        let actual = batch.export_sources("DRINT", &second.join("world.glb"), &|_, _, _| {})?;
        let hits = batch.models.hits;
        batch.export_sources("DRINT", &third.join("world.glb"), &|_, _, _| {})?;
        assert!(
            batch.models.hits > hits,
            "identical actor inputs must reuse conversion"
        );
        assert_eq!(
            serde_json::to_vec(&baseline.scripts)?,
            serde_json::to_vec(&actual.scripts)?
        );
        assert_eq!(
            serde_json::to_vec(&baseline.animations)?,
            serde_json::to_vec(&actual.animations)?
        );
        assert_eq!(
            serde_json::to_vec(&baseline.player)?,
            serde_json::to_vec(&actual.player)?
        );
        assert_eq!(
            serde_json::to_vec(&baseline.environment)?,
            serde_json::to_vec(&actual.environment)?
        );
        fn actor_files(
            root: &std::path::Path,
        ) -> anyhow::Result<std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>> {
            let directory = root.join("world.player-models");
            walkdir::WalkDir::new(&directory)
                .into_iter()
                .filter_map(|item| match item {
                    Ok(item) if item.file_type().is_file() => Some(Ok(item.into_path())),
                    Ok(_) => None,
                    Err(error) => Some(Err(error)),
                })
                .map(|path| {
                    let path = path?;
                    Ok((
                        path.strip_prefix(&directory)?.to_owned(),
                        std::fs::read(path)?,
                    ))
                })
                .collect()
        }
        let expected = actor_files(&expected)?;
        assert!(!expected.is_empty());
        assert_eq!(expected, actor_files(&second)?);
        assert_eq!(expected, actor_files(&third)?);
        Ok(())
    }

    #[test]
    fn actor_media_key_distinguishes_geometry_palette_name_and_draw_flags() -> anyhow::Result<()> {
        let Ok(install) = crate::install::GameInstall::locate(None) else {
            eprintln!("skipped: no install (actor media input identity)");
            return Ok(());
        };
        let files = crate::native::Files::scan(&install, false)?;
        let world = crate::runtime::geometry::world(&files, "START")?;
        let model = &world
            .models
            .first()
            .expect("START has installed models")
            .model;
        let key = crate::player_export::models::model_key("MODEL", model, &world.palette, false)?;
        let mut animation_only = model.clone();
        animation_only
            .frame_vertex_data
            .push(rgpre::import::model3d::FrameVertexData { coords: vec![] });
        assert_eq!(
            key,
            crate::player_export::models::model_key(
                "MODEL",
                &animation_only,
                &world.palette,
                false
            )?,
            "separately prepared animation poses do not enter static GLBs"
        );
        let mut changed = model.clone();
        changed.header.radius = changed.header.radius.wrapping_add(1);
        let mut palette = rgpre::import::palette::Palette {
            colors: world.palette.colors,
        };
        palette.colors[1][0] ^= 1;
        for other in [
            crate::player_export::models::model_key("OTHER", model, &world.palette, false)?,
            crate::player_export::models::model_key("MODEL", &changed, &world.palette, false)?,
            crate::player_export::models::model_key("MODEL", model, &palette, false)?,
            crate::player_export::models::model_key("MODEL", model, &world.palette, true)?,
        ] {
            assert_ne!(key, other);
        }
        Ok(())
    }

    #[test]
    fn prepared_metadata_retains_legacy_decimal_decode() -> anyhow::Result<()> {
        let value = serde_json::json!({
            "position": [-9.600000381469727, -0.0, 1.2345678901234567],
            "integer": 17,
            "name": "metadata",
        });
        let bytes = serde_json::to_vec(&value)?;
        let legacy: serde_json::Value = serde_json::from_slice(&bytes)?;
        let prepared = super::decode_exported_metadata(&value)?;
        assert_eq!(serde_json::to_vec(&prepared)?, serde_json::to_vec(&legacy)?);
        Ok(())
    }
}

/// Case-insensitive lookup, because the GOG tree mixes upper and lower case.
pub fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
}

/// `WORLD.INI` index of a scene name: a world ID or a map stem.
pub fn world_index(install: &GameInstall, name: &str) -> anyhow::Result<u32> {
    Ok(resolve_world(&read_worlds(install)?, name)?.index)
}

/// WORLD.INI IDs and map-stem aliases accepted by native and browser scene selection.
pub fn world_names(install: &GameInstall) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in read_worlds(install)?.entries {
        names.push(entry.index.to_string());
        let map = map_path(install, &entry.map)?;
        let stem = map
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                anyhow::anyhow!("world {}: invalid map path {}", entry.index, entry.map)
            })?;
        names.push(stem.to_ascii_uppercase());
    }
    names.sort();
    names.dedup();
    Ok(names)
}

/// Debug world IDs and map labels from the installed WORLD.INI.
pub fn world_options(install: &GameInstall) -> anyhow::Result<Vec<[String; 2]>> {
    crate::game::world_options_from_ini(read_worlds(install)?)
}

/// Enumerate installed world identities, including shared maps with distinct palettes.
pub fn read_worlds(install: &GameInstall) -> anyhow::Result<WorldIni> {
    let path = world_ini::find_world_ini(&install.root)
        .ok_or_else(|| anyhow::anyhow!("missing WORLD.INI"))?;
    Ok(WorldIni::parse(&std::fs::read_to_string(path)?))
}

fn map_path(install: &GameInstall, path: &str) -> anyhow::Result<PathBuf> {
    let filename = path
        .rsplit(['\\', '/'])
        .next()
        .ok_or_else(|| anyhow::anyhow!("empty map path"))?;
    find_file(&install.maps(), filename).ok_or_else(|| anyhow::anyhow!("missing map {path}"))
}

/// Rebuild every world variant plus the traditional map-stem aliases.
/// Numeric filenames preserve worlds that share geometry but use different palettes.
pub fn export_all_worlds(install: &GameInstall, out: &Path) -> anyhow::Result<()> {
    crate::sound_export::export(install, out)?;
    let worlds = read_worlds(install)?;
    anyhow::ensure!(!worlds.entries.is_empty(), "WORLD.INI contains no worlds");
    let mut aliases = std::collections::HashSet::new();
    let mut failures = Vec::new();
    for entry in &worlds.entries {
        let name = entry.index.to_string();
        let path = out.join(format!("{name}.glb"));
        match export_scene(install, &name, &path) {
            Ok(()) => {
                let map = map_path(install, &entry.map)?;
                let stem = map
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| anyhow::anyhow!("invalid map stem"))?
                    .to_ascii_uppercase();
                if aliases.insert(stem.clone()) {
                    std::fs::copy(&path, out.join(format!("{stem}.glb")))?;
                    std::fs::copy(
                        path.with_extension("animations"),
                        out.join(format!("{stem}.animations")),
                    )?;
                    std::fs::copy(
                        path.with_extension("scripts"),
                        out.join(format!("{stem}.scripts")),
                    )?;
                    std::fs::copy(
                        path.with_extension("player"),
                        out.join(format!("{stem}.player")),
                    )?;
                    std::fs::copy(
                        path.with_extension("environment"),
                        out.join(format!("{stem}.environment")),
                    )?;
                }
                println!("world {name}: {} -> {}", entry.map, path.display());
            }
            Err(error) => failures.push(format!("world {name}: {error:#}")),
        }
    }
    anyhow::ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_selection_preserves_terrain_and_palette_variants() {
        let worlds = WorldIni::parse(
            "world_map[0]=MAPS\\intro.rgm\nworld_world[0]=MAPS\\shore.WLD\nworld_palette[0]=3DART\\dusk.COL\n\
             world_map[1]=MAPS\\town.rgm\nworld_palette[1]=3DART\\day.COL\n\
             world_map[27]=MAPS\\town.rgm\nworld_palette[27]=3DART\\night.COL\n",
        );
        let intro = resolve_world(&worlds, "INTRO").unwrap();
        assert_eq!(intro.world.as_deref(), Some("MAPS\\shore.WLD"));
        assert_eq!(intro.palette, "3DART\\dusk.COL");
        assert_eq!(resolve_world(&worlds, "town").unwrap().index, 1);
        assert_eq!(
            resolve_world(&worlds, "27").unwrap().palette,
            "3DART\\night.COL"
        );
        assert!(resolve_world(&worlds, "town").unwrap().world.is_none());
        for invalid in ["", "../town", "unknown", "999", "/tmp/town"] {
            assert!(resolve_world(&worlds, invalid).is_err());
        }
    }

    #[test]
    fn installed_worlds_resolve_all_required_files() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
        let Ok(install) = GameInstall::locate(Some(&root)) else {
            eprintln!("skipped: no install (installed world check)");
            return;
        };
        let worlds = read_worlds(&install).unwrap();
        assert!(!worlds.entries.is_empty());
        for entry in worlds.entries {
            map_path(&install, &entry.map).unwrap();
            if let Some(path) = entry.world {
                map_path(&install, &path).unwrap();
            }
            let path = world_ini::find_palette_on_disk(&install.root, &entry.palette).unwrap();
            rgpre::import::palette::Palette::parse(&std::fs::read(path).unwrap()).unwrap();
        }
    }
}
