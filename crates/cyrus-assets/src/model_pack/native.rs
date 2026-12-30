//! Native generation and content-checked local pack publication, without game-install writes.
use super::{Geometry, Refined, Selection};
use crate::install::GameInstall;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// A completed generation. The manifest is published only after every listed artifact exists.
#[derive(Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub install: PathBuf,
    pub meshes: BTreeMap<String, String>,
}

pub fn directory() -> PathBuf {
    cyrus_config::cache_dir().join("reworked-models/v1")
}

pub fn selection_file() -> PathBuf {
    cyrus_config::config_dir().join("asset-pack.json")
}

pub fn load_selection() -> Result<Selection> {
    cyrus_config::read(&selection_file())?
        .map(|bytes| {
            serde_json::from_slice(&bytes).context("asset-pack.json: invalid asset pack selection")
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

pub fn save_selection(selection: Selection) -> Result<()> {
    let path = selection_file();
    publish(
        path.parent()
            .context("asset pack selection has no parent")?,
        "asset-pack.json",
        &serde_json::to_vec(&selection)?,
    )
}

impl Manifest {
    pub fn load(folder: &Path) -> Result<Self> {
        let file = folder.join("manifest.json");
        let bytes = cyrus_config::read(&file)?.with_context(|| {
            format!(
                "{}: generate reworked assets in the launcher first",
                file.display()
            )
        })?;
        let manifest: Self =
            serde_json::from_slice(&bytes).with_context(|| file.display().to_string())?;
        ensure!(
            manifest.version == 1 && !manifest.meshes.is_empty(),
            "{}: incomplete or unsupported model pack",
            file.display()
        );
        ensure!(
            manifest.meshes.len() <= 100_000
                && manifest
                    .meshes
                    .iter()
                    .all(|(key, digest)| valid_digest(key) && valid_digest(digest)),
            "{}: invalid model pack identities",
            file.display()
        );
        for key in manifest.meshes.keys() {
            let path = folder.join(format!("{key}.json"));
            let size = path
                .metadata()
                .with_context(|| {
                    format!(
                        "{}: incomplete model pack; regenerate in launcher",
                        path.display()
                    )
                })?
                .len();
            ensure!(
                (1..=32 * 1024 * 1024).contains(&size),
                "{}: invalid model pack artifact size",
                path.display()
            );
        }
        Ok(manifest)
    }

    pub fn read(&self, folder: &Path, geometry: &Geometry) -> Result<Option<Refined>> {
        let key = geometry.key()?;
        let Some(digest) = self.meshes.get(&key) else {
            return Ok(None);
        };
        let path = folder.join(format!("{key}.json"));
        ensure!(
            path.metadata()
                .with_context(|| path.display().to_string())?
                .len()
                <= 32 * 1024 * 1024,
            "{}: model pack artifact exceeds decoding budget",
            path.display()
        );
        let bytes = cyrus_config::read(&path)?
            .with_context(|| format!("{}: missing generated model", path.display()))?;
        ensure!(
            blake3::hash(&bytes).to_hex().as_str() == digest,
            "{}: generated model checksum mismatch; regenerate in launcher",
            path.display()
        );
        let refined: Refined =
            serde_json::from_slice(&bytes).with_context(|| path.display().to_string())?;
        refined.validate(geometry.positions.len())?;
        Ok(Some(refined))
    }
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn publish(folder: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let target = folder.join(name);
    let temporary = folder.join(format!("{name}.{}.tmp", std::process::id()));
    cyrus_config::write(&temporary, bytes)?;
    std::fs::rename(&temporary, &target)
        .with_context(|| format!("{}: publish model pack", target.display()))
}

/// Generate static scenery only, one world at a time; no startup, audio or movie preparation.
/// A failed generation never publishes a completion manifest or changes the current selection.
pub fn generate(install: &GameInstall, folder: &Path, progress: &dyn Fn(&str)) -> Result<Manifest> {
    let folder = install.cache_path(folder)?;
    let source = crate::native::Files::scan(install, false)?;
    let options = crate::game::world_options(&source)?;
    let mut manifest = Manifest {
        version: 1,
        install: install.root.clone(),
        meshes: BTreeMap::new(),
    };
    let mut seen = std::collections::BTreeSet::new();
    for [world, name] in options {
        progress(&format!("Generating static models: {name} ({world})"));
        let geometry = crate::runtime::geometry::world(&source, &world)?;
        generate_glb(&geometry.glb, &folder, &mut manifest, &mut seen)
            .with_context(|| format!("world {world} {name}: generating model pack"))?;
    }
    ensure!(
        !manifest.meshes.is_empty(),
        "no supported curved static scenery was found in {}",
        install.root.display()
    );
    publish(&folder, "manifest.json", &serde_json::to_vec(&manifest)?)?;
    progress(&format!(
        "Generated {} unique static primitives",
        manifest.meshes.len()
    ));
    Ok(manifest)
}

fn generate_glb(
    bytes: &[u8],
    folder: &Path,
    manifest: &mut Manifest,
    seen: &mut std::collections::BTreeSet<String>,
) -> Result<()> {
    let glb = gltf::Gltf::from_slice(bytes)?;
    let buffer = glb
        .blob
        .as_deref()
        .context("world GLB has no embedded geometry buffer")?;
    let mut meshes = std::collections::BTreeSet::new();
    for node in glb.nodes() {
        let Some(name) = node.name() else { continue };
        let Some((index, _)) = name.split_once('_') else {
            continue;
        };
        if index.strip_prefix('S').is_none_or(|digits| {
            digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            continue;
        }
        if let Some(mesh) = node.mesh() {
            meshes.insert(mesh.index());
        }
    }
    for mesh in glb.meshes().filter(|mesh| meshes.contains(&mesh.index())) {
        for primitive in mesh.primitives() {
            if primitive.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let extras: serde_json::Value = primitive
                .extras()
                .as_ref()
                .map(|value| serde_json::from_str(value.get()))
                .transpose()?
                .unwrap_or_default();
            if extras.get("rgpre_geometry").is_some() {
                continue;
            }
            let reader = primitive.reader(|_| Some(buffer));
            let positions = reader
                .read_positions()
                .context("static primitive missing positions")?
                .collect::<Vec<_>>();
            let indices = reader
                .read_indices()
                .map(|indices| indices.into_u32().collect())
                .unwrap_or_else(|| (0..positions.len() as u32).collect());
            let geometry = Geometry { positions, indices };
            if geometry.positions.len() > 60_000 || geometry.indices.len() > 15_000 {
                continue;
            }
            let key = geometry.key()?;
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(refined) = geometry.refine()? {
                refined.validate(geometry.positions.len())?;
                let bytes = serde_json::to_vec(&refined)?;
                let digest = blake3::hash(&bytes).to_hex().to_string();
                publish(folder, &format!("{key}.json"), &bytes)?;
                manifest.meshes.insert(key, digest);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_manifest_and_unsafe_identity_are_rejected() {
        let dir = std::env::temp_dir().join(format!("cyrus-model-pack-{}", std::process::id()));
        assert!(Manifest::load(&dir).is_err());
        let manifest = Manifest {
            version: 1,
            install: PathBuf::new(),
            meshes: BTreeMap::from([("../escape".into(), "a".repeat(64))]),
        };
        publish(
            &dir,
            "manifest.json",
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(Manifest::load(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_and_corrupt_artifacts_do_not_activate() {
        let folder =
            std::env::temp_dir().join(format!("cyrus-pack-integrity-{}", std::process::id()));
        let geometry = Geometry {
            positions: vec![[0., 0., 0.]; 3],
            indices: vec![0, 1, 2],
        };
        let key = geometry.key().unwrap();
        let manifest = Manifest {
            version: 1,
            install: PathBuf::new(),
            meshes: BTreeMap::from([(key.clone(), "a".repeat(64))]),
        };
        publish(
            &folder,
            "manifest.json",
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(Manifest::load(&folder).is_err());
        publish(&folder, &format!("{key}.json"), b"corrupt").unwrap();
        assert!(manifest.read(&folder, &geometry).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
