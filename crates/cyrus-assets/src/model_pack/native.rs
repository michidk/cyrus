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
    pub groups: BTreeMap<String, Vec<String>>,
}

pub fn directory() -> PathBuf {
    cyrus_config::cache_dir().join("reworked-models/v2")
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
            manifest.version == 2 && !manifest.meshes.is_empty(),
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
        ensure!(
            !manifest.groups.is_empty()
                && manifest.groups.iter().all(|(identity, parts)| {
                    valid_digest(identity)
                        && !parts.is_empty()
                        && parts.len() <= 8
                        && parts.iter().all(|key| manifest.meshes.contains_key(key))
                }),
            "{}: invalid model replacement groups",
            file.display()
        );
        let mut visible = std::collections::BTreeSet::new();
        for (key, digest) in &manifest.meshes {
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
            let bytes = cyrus_config::read(&path)?.with_context(|| path.display().to_string())?;
            ensure!(
                blake3::hash(&bytes).to_hex().as_str() == digest,
                "{}: incomplete or corrupt model pack; regenerate in launcher",
                path.display()
            );
            let artifact: Refined =
                serde_json::from_slice(&bytes).with_context(|| path.display().to_string())?;
            artifact.validate(60_000)?;
            ensure!(
                artifact.hidden || artifact.surface.is_some(),
                "{}: artifact does not contain its declared remodel or covered source layer",
                path.display()
            );
            if !artifact.hidden {
                visible.insert(key);
            }
        }
        ensure!(
            manifest.groups.values().all(|parts| parts
                .iter()
                .filter(|key| visible.contains(key))
                .count()
                == 1),
            "{}: each source group must contain one complete remodel",
            file.display()
        );
        Ok(manifest)
    }

    /// A model switches only when every original primitive matches one completed source group.
    pub fn supports(&self, mut keys: Vec<String>) -> bool {
        keys.sort();
        self.groups.values().any(|parts| {
            let mut expected = parts.clone();
            expected.sort();
            expected == keys
        })
    }

    pub fn read(&self, folder: &Path, geometry: &Geometry, model: &str) -> Result<Option<Refined>> {
        let key = geometry.model_key(model)?;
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

/// Generate supported named static remodels only; no startup, audio, movie or third-party game data.
/// A failed generation never publishes a completion manifest or changes the current selection.
pub fn generate(install: &GameInstall, folder: &Path, progress: &dyn Fn(&str)) -> Result<Manifest> {
    let folder = install.cache_path(folder)?;
    let source = crate::native::Files::scan(install, false)?;
    let options = crate::game::world_options(&source)?;
    let mut manifest = Manifest {
        version: 2,
        install: install.root.clone(),
        meshes: BTreeMap::new(),
        groups: BTreeMap::new(),
    };
    let mut seen = std::collections::BTreeSet::new();
    for [world, name] in options {
        progress(&format!(
            "Generating supported barrel remodels: {name} ({world})"
        ));
        let geometry = crate::runtime::geometry::world(&source, &world)?;
        generate_glb(&geometry.glb, &folder, &mut manifest, &mut seen)
            .with_context(|| format!("world {world} {name}: generating model pack"))?;
    }
    ensure!(
        !manifest.meshes.is_empty(),
        "no supported BARREL source geometry was found in {}",
        install.root.display()
    );
    publish(
        &folder,
        "ATTRIBUTION.txt",
        super::cooperage::ATTRIBUTION.as_bytes(),
    )?;
    publish(&folder, "manifest.json", &serde_json::to_vec(&manifest)?)?;
    progress(&format!(
        "Generated {} unique barrel remodels with new geometry and materials",
        manifest.groups.len()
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
        let Some((index, model)) = name.split_once('_') else {
            continue;
        };
        if index.strip_prefix('S').is_none_or(|digits| {
            digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            continue;
        }
        if !model.eq_ignore_ascii_case("barrel") {
            continue;
        }
        if let Some(mesh) = node.mesh()
            && mesh.primitives().count() == 2
        {
            meshes.insert(mesh.index());
        }
    }
    for mesh in glb.meshes().filter(|mesh| meshes.contains(&mesh.index())) {
        let mut parts = Vec::new();
        for primitive in mesh.primitives() {
            if primitive.mode() != gltf::mesh::Mode::Triangles {
                parts.clear();
                break;
            }
            let extras: serde_json::Value = primitive
                .extras()
                .as_ref()
                .map(|value| serde_json::from_str(value.get()))
                .transpose()?
                .unwrap_or_default();
            if extras.get("rgpre_geometry").is_some() {
                parts.clear();
                break;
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
                parts.clear();
                break;
            }
            let key = geometry.model_key("barrel")?;
            parts.push((key, geometry));
        }
        if manifest.supports(parts.iter().map(|(key, _)| key.clone()).collect()) {
            continue;
        }
        let parts: Vec<_> = parts
            .into_iter()
            .map(|(key, geometry)| {
                let refined = super::cooperage::barrel(&geometry)?;
                Ok((key, geometry, refined))
            })
            .collect::<Result<_>>()?;
        if parts.len() != 2
            || parts.iter().filter(|(_, _, part)| part.is_some()).count() != 1
            || parts
                .iter()
                .any(|(_, geometry, part)| part.is_none() && !super::cooperage::caps(geometry))
        {
            continue;
        }
        let mut keys: Vec<_> = parts.iter().map(|(key, _, _)| key.clone()).collect();
        keys.sort();
        let identity = blake3::hash(keys.join(":").as_bytes()).to_hex().to_string();
        manifest.groups.insert(identity, keys);
        for (key, geometry, refined) in parts {
            if seen.insert(key.clone()) {
                let refined = refined.unwrap_or(Refined {
                    vertices: Vec::new(),
                    surface: None,
                    hidden: true,
                });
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
    fn installed_cooperage_builds_complete_group() {
        let root = std::env::var_os("REDGUARD_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
        if !root.exists() {
            eprintln!("skipped: no install for cooperage source geometry");
            return;
        }
        let install = GameInstall::open(&root).unwrap();
        let source = crate::native::Files::scan(&install, false).unwrap();
        let world = crate::runtime::geometry::world(&source, "ISLAND").unwrap();
        let folder =
            std::env::temp_dir().join(format!("cyrus-cooperage-source-{}", std::process::id()));
        let mut manifest = Manifest {
            version: 2,
            install: install.root,
            meshes: BTreeMap::new(),
            groups: BTreeMap::new(),
        };
        generate_glb(&world.glb, &folder, &mut manifest, &mut Default::default()).unwrap();
        assert!(
            !manifest.meshes.is_empty(),
            "installed barrels must generate actual remodels"
        );
        publish(
            &folder,
            "manifest.json",
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let completed = Manifest::load(&folder).unwrap();
        assert_eq!(completed.groups.len(), manifest.groups.len());
        for keys in completed.groups.values() {
            assert!(completed.supports(keys.clone()));
            assert!(!completed.supports(keys[1..].to_vec()));
        }
        for key in manifest.meshes.keys() {
            let bytes = std::fs::read(folder.join(format!("{key}.json"))).unwrap();
            let remodeled: Refined = serde_json::from_slice(&bytes).unwrap();
            assert!(
                remodeled.hidden
                    || (remodeled.surface.is_some() && remodeled.vertices.len() > 5_000)
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn incomplete_manifest_and_unsafe_identity_are_rejected() {
        let dir = std::env::temp_dir().join(format!("cyrus-model-pack-{}", std::process::id()));
        assert!(Manifest::load(&dir).is_err());
        let manifest = Manifest {
            version: 2,
            install: PathBuf::new(),
            meshes: BTreeMap::from([("../escape".into(), "a".repeat(64))]),
            groups: BTreeMap::new(),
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
        let key = geometry.model_key("barrel").unwrap();
        let manifest = Manifest {
            version: 2,
            install: PathBuf::new(),
            meshes: BTreeMap::from([(key.clone(), "a".repeat(64))]),
            groups: BTreeMap::from([(key.clone(), vec![key.clone()])]),
        };
        publish(
            &folder,
            "manifest.json",
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(Manifest::load(&folder).is_err());
        publish(&folder, &format!("{key}.json"), b"corrupt").unwrap();
        assert!(manifest.read(&folder, &geometry, "barrel").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
