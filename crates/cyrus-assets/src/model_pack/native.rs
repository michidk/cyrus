//! Native generation and content-checked local pack publication, without game-install writes.
use super::{Geometry, Refined, Selection, cooperage::UpstreamBarrel};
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

/// Decoded content for one running pack. Disk checksums are still checked on every use.
#[derive(Default)]
pub struct ArtifactCache(BTreeMap<String, Refined>);

pub fn directory() -> PathBuf {
    cyrus_config::cache_dir().join("reworked-models/v3")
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
            manifest.version == 3 && !manifest.meshes.is_empty(),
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
            let path = folder.join(format!("{digest}.json"));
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
                (1..=64 * 1024 * 1024).contains(&size),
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
                !artifact.hidden
                    && artifact
                        .surface
                        .as_ref()
                        .is_some_and(
                            |surface| !surface.normal_rgba.is_empty() && !surface.tint.is_empty()
                        ),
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
                == 2
                && parts.len() == 2),
            "{}: each source group must contain both upstream material parts",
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
        let Some((digest, bytes)) = self.checked_artifact(folder, geometry, model)? else {
            return Ok(None);
        };
        let path = folder.join(format!("{digest}.json"));
        let refined: Refined =
            serde_json::from_slice(&bytes).with_context(|| path.display().to_string())?;
        refined.validate(geometry.positions.len())?;
        Ok(Some(refined))
    }

    /// Decode each content ID once, rechecking disk bytes and source mappings on every request.
    pub fn read_cached<'a>(
        &self,
        folder: &Path,
        geometry: &Geometry,
        model: &str,
        cache: &'a mut ArtifactCache,
    ) -> Result<Option<&'a Refined>> {
        let Some((digest, bytes)) = self.checked_artifact(folder, geometry, model)? else {
            return Ok(None);
        };
        let refined = match cache.0.entry(digest.to_owned()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let path = folder.join(format!("{digest}.json"));
                let refined: Refined =
                    serde_json::from_slice(&bytes).with_context(|| path.display().to_string())?;
                refined.validate(geometry.positions.len())?;
                entry.insert(refined)
            }
        };
        refined.validate(geometry.positions.len())?;
        Ok(Some(refined))
    }

    fn checked_artifact(
        &self,
        folder: &Path,
        geometry: &Geometry,
        model: &str,
    ) -> Result<Option<(&str, Vec<u8>)>> {
        let key = geometry.model_key(model)?;
        let Some(digest) = self.meshes.get(&key) else {
            return Ok(None);
        };
        let path = folder.join(format!("{digest}.json"));
        ensure!(
            path.metadata()
                .with_context(|| path.display().to_string())?
                .len()
                <= 64 * 1024 * 1024,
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
        Ok(Some((digest, bytes)))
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
    let output = folder.join("upstream-output");
    progress(
        "Running pinned upstream cooperage, scanned materials and Blender AO; no custom fallback",
    );
    let status = std::process::Command::new(std::env::var_os("CYRUS_REWORKED_PYTHON").unwrap_or_else(|| "python3".into()))
        .arg("-c").arg(include_str!("upstream.py"))
        .arg("--cache").arg(folder.join("upstream-cache"))
        .arg("--output").arg(&output)
        .arg("--blender").arg(std::env::var_os("CYRUS_REWORKED_BLENDER").unwrap_or_else(|| "blender".into()))
        .arg("--parent").arg(std::process::id().to_string())
        .env("OPENBLAS_NUM_THREADS", "2").env("OMP_NUM_THREADS", "2")
        .status().context("upstream generation needs Python with numpy, scipy, Pillow, plus Blender; see setup documentation")?;
    ensure!(
        status.success(),
        "upstream cooperage generation failed ({status}); previous pack and selection retained, no custom material fallback"
    );
    let upstream = UpstreamBarrel::read(&output)?;
    let source = crate::native::Files::scan(install, false)?;
    let options = crate::game::world_options(&source)?;
    let mut manifest = Manifest {
        version: 3,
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
        generate_glb(&geometry.glb, &folder, &mut manifest, &mut seen, &upstream)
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
    upstream: &UpstreamBarrel,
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
        let body = parts
            .iter()
            .filter(|(_, geometry)| super::cooperage::source_part(geometry, false))
            .count();
        let caps = parts
            .iter()
            .filter(|(_, geometry)| super::cooperage::source_part(geometry, true))
            .count();
        if parts.len() != 2 || body != 1 || caps != 1 {
            continue;
        }
        let mut keys: Vec<_> = parts.iter().map(|(key, _)| key.clone()).collect();
        keys.sort();
        let identity = blake3::hash(keys.join(":").as_bytes()).to_hex().to_string();
        manifest.groups.insert(identity, keys);
        for (key, geometry) in parts {
            if seen.insert(key.clone()) {
                let refined =
                    upstream.convert(&geometry, super::cooperage::source_part(&geometry, true))?;
                refined.validate(geometry.positions.len())?;
                let bytes = serde_json::to_vec(&refined)?;
                let digest = blake3::hash(&bytes).to_hex().to_string();
                publish(folder, &format!("{digest}.json"), &bytes)?;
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
    fn cached_artifacts_reuse_decoding_but_reject_changed_disk_bytes() {
        let source = Geometry {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
        };
        let refined = Refined {
            vertices: (0..3)
                .map(|_| crate::model_pack::Vertex {
                    position: [0.0; 3],
                    normal: [0.0, 1.0, 0.0],
                    source: [0; 2],
                    weight: 0.0,
                })
                .collect(),
            surface: None,
            hidden: false,
        };
        let folder = std::env::temp_dir().join(format!("cyrus-pack-cache-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let bytes = serde_json::to_vec(&refined).unwrap();
        let digest = blake3::hash(&bytes).to_hex().to_string();
        let path = folder.join(format!("{digest}.json"));
        std::fs::write(&path, bytes).unwrap();
        let manifest = Manifest {
            version: 3,
            install: Default::default(),
            meshes: [(source.model_key("barrel").unwrap(), digest)].into(),
            groups: Default::default(),
        };
        let mut cache = ArtifactCache::default();
        let first = std::ptr::from_ref(
            manifest
                .read_cached(&folder, &source, "barrel", &mut cache)
                .unwrap()
                .unwrap(),
        );
        let second = std::ptr::from_ref(
            manifest
                .read_cached(&folder, &source, "barrel", &mut cache)
                .unwrap()
                .unwrap(),
        );
        assert!(std::ptr::eq(first, second));
        std::fs::write(&path, b"corrupt").unwrap();
        assert!(
            manifest
                .read_cached(&folder, &source, "barrel", &mut cache)
                .is_err()
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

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
        let upstream_folder = std::env::var_os("CYRUS_REWORKED_UPSTREAM_OUTPUT").expect(
            "installed model-pack tests require CYRUS_REWORKED_UPSTREAM_OUTPUT from upstream.py",
        );
        let upstream = UpstreamBarrel::read(Path::new(&upstream_folder)).unwrap();
        let mut manifest = Manifest {
            version: 3,
            install: install.root,
            meshes: BTreeMap::new(),
            groups: BTreeMap::new(),
        };
        generate_glb(
            &world.glb,
            &folder,
            &mut manifest,
            &mut Default::default(),
            &upstream,
        )
        .unwrap();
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
        for digest in manifest.meshes.values() {
            let bytes = std::fs::read(folder.join(format!("{digest}.json"))).unwrap();
            let remodeled: Refined = serde_json::from_slice(&bytes).unwrap();
            assert!(
                !remodeled.hidden && remodeled.surface.is_some() && !remodeled.vertices.is_empty()
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn incomplete_manifest_and_unsafe_identity_are_rejected() {
        let dir = std::env::temp_dir().join(format!("cyrus-model-pack-{}", std::process::id()));
        assert!(Manifest::load(&dir).is_err());
        let manifest = Manifest {
            version: 3,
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
            version: 3,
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
        publish(&folder, &format!("{}.json", "a".repeat(64)), b"corrupt").unwrap();
        assert!(manifest.read(&folder, &geometry, "barrel").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
