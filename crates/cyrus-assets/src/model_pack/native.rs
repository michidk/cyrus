//! Native generation and content-checked local pack publication, without game-install writes.
use super::{Geometry, Refined, Selection, cooperage::UpstreamModel};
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
    pub models: std::collections::BTreeSet<String>,
}

/// Decoded content for one running pack. Disk checksums are still checked on every use.
#[derive(Default)]
pub struct ArtifactCache(BTreeMap<String, Refined>);

pub fn directory() -> PathBuf {
    cyrus_config::cache_dir().join("reworked-models/v5")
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
            manifest.version == 5 && !manifest.meshes.is_empty(),
            "{}: incomplete or unsupported model pack",
            file.display()
        );
        ensure!(
            !manifest.models.is_empty()
                && manifest.models.len() <= 100_000
                && manifest.models.iter().all(|model| !model.is_empty()
                    && model
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_#".contains(&byte))),
            "{}: invalid model coverage",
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
                        && parts.len() <= 64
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
                artifact.hidden
                    || (artifact
                        .surface
                        .as_ref()
                        .is_some_and(
                            |surface| !surface.normal_rgba.is_empty() && !surface.tint.is_empty()
                        )
                        && artifact.parts.iter().all(|part| part
                            .surface
                            .as_ref()
                            .is_some_and(|surface| !surface.normal_rgba.is_empty()
                                && !surface.tint.is_empty()))),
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
                >= 1),
            "{}: each source group must contain a complete visible remodel",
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
    std::fs::create_dir_all(&folder)?;
    let output = folder.join("upstream-output");
    let source = crate::native::Files::scan(install, false)?;
    let mut groups = BTreeMap::new();
    for [world, name] in crate::game::world_options(&source)? {
        progress(&format!(
            "Inventorying original static models: {name} ({world})"
        ));
        let geometry = crate::runtime::geometry::world(&source, &world)?;
        collect_glb(&geometry.glb, &mut groups)
            .with_context(|| format!("world {world} {name}: inventorying model pack sources"))?;
    }
    let requested: std::collections::BTreeSet<_> =
        groups.values().map(|(model, _)| model).collect();
    publish(&folder, "requested.json", &serde_json::to_vec(&requested)?)?;
    publish(
        &folder,
        "upstream-sources.json",
        include_bytes!("upstream-sources.json"),
    )?;
    publish(
        &folder,
        "upstream-adapter.py",
        include_bytes!("upstream.py"),
    )?;
    progress(
        "Running compatible pinned upstream recipes; unsupported models remain Original with a coverage report",
    );
    let status = std::process::Command::new(std::env::var_os("CYRUS_REWORKED_PYTHON").unwrap_or_else(|| "python3".into()))
        .arg(folder.join("upstream-adapter.py"))
        .arg("--cache").arg(folder.join("upstream-cache"))
        .arg("--output").arg(&output)
        .arg("--catalog").arg(folder.join("upstream-sources.json"))
        .arg("--requested").arg(folder.join("requested.json"))
        .arg("--blender").arg(std::env::var_os("CYRUS_REWORKED_BLENDER").unwrap_or_else(|| "blender".into()))
        .arg("--parent").arg(std::process::id().to_string())
        .env("OPENBLAS_NUM_THREADS", "2").env("OMP_NUM_THREADS", "2")
        .status().context("upstream generation needs Python with numpy, scipy, Pillow, plus Blender; see setup documentation")?;
    ensure!(
        status.success(),
        "upstream generation failed ({status}); previous pack and selection retained"
    );
    let generated: std::collections::BTreeSet<String> =
        serde_json::from_slice(&std::fs::read(output.join("models.json"))?)?;
    let mut manifest = Manifest {
        version: 5,
        install: install.root.clone(),
        meshes: BTreeMap::new(),
        groups: BTreeMap::new(),
        models: Default::default(),
    };
    let mut coverage: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.join("coverage.json"))?)?;
    let mut bindings = BTreeMap::new();
    let mut current_model = String::new();
    let mut current = None;
    let mut ordered: Vec<_> = groups.into_iter().collect();
    ordered.sort_by(|(_, (first, _)), (_, (second, _))| first.cmp(second));
    for (identity, (model, parts)) in ordered {
        if !generated.contains(&model) {
            continue;
        }
        if current_model != model {
            current = Some(UpstreamModel::read(&output, &model)?);
            current_model = model.clone();
        }
        let upstream = current.as_ref().context("upstream model was loaded")?;
        let bound = bind_model(
            &folder,
            &mut manifest,
            identity.clone(),
            &model,
            &parts,
            upstream,
        )?;
        bindings.insert(identity, serde_json::json!({
            "model": model,
            "status": if bound { "reworked" } else { "original" },
            "reason": if bound { "complete source group" } else { "source primitive shared by incompatible model variants" },
        }));
    }
    ensure!(
        !manifest.meshes.is_empty(),
        "no compatible static upstream remodel completed"
    );
    publish(
        &folder,
        "ATTRIBUTION.txt",
        super::cooperage::ATTRIBUTION.as_bytes(),
    )?;
    coverage["bindings"] = serde_json::to_value(bindings)?;
    coverage["bound_models"] = serde_json::to_value(&manifest.models)?;
    publish(
        &folder,
        "coverage.json",
        &serde_json::to_vec_pretty(&coverage)?,
    )?;
    publish(&folder, "manifest.json", &serde_json::to_vec(&manifest)?)?;
    progress(&format!(
        "Generated {} source groups from {} upstream model recipes; see coverage.json for Original models",
        manifest.groups.len(),
        manifest.models.len()
    ));
    Ok(manifest)
}

fn bind_model(
    folder: &Path,
    manifest: &mut Manifest,
    identity: String,
    model: &str,
    parts: &[Geometry],
    upstream: &UpstreamModel,
) -> Result<bool> {
    let materials = upstream.materials();
    let mut keys = Vec::new();
    let mut pending = Vec::new();
    for (index, geometry) in parts.iter().enumerate() {
        let key = geometry.model_key(model)?;
        keys.push(key.clone());
        let names: Vec<_> = if model == "barrel" && parts.len() == 2 {
            vec![if super::cooperage::source_part(geometry, true) {
                "iron"
            } else {
                "red oak"
            }]
        } else {
            materials
                .iter()
                .enumerate()
                .filter(|(number, _)| number % parts.len() == index)
                .map(|(_, name)| *name)
                .collect()
        };
        let mut refined = if let Some(name) = names.first() {
            upstream.convert(geometry, name)?
        } else {
            Refined {
                vertices: Vec::new(),
                surface: None,
                hidden: true,
                parts: Vec::new(),
            }
        };
        for name in names.iter().skip(1) {
            let mut part = upstream.convert(geometry, name)?;
            refined.parts.append(&mut part.parts);
            refined.parts.push(part);
        }
        refined.validate(geometry.positions.len())?;
        let bytes = serde_json::to_vec(&refined)?;
        ensure!(
            bytes.len() <= 64 * 1024 * 1024,
            "{model}: generated material group exceeds artifact decoding budget"
        );
        let digest = blake3::hash(&bytes).to_hex().to_string();
        if manifest
            .meshes
            .get(&key)
            .is_some_and(|existing| existing != &digest)
        {
            return Ok(false);
        }
        pending.push((key, digest, bytes));
    }
    for (key, digest, bytes) in pending {
        publish(folder, &format!("{digest}.json"), &bytes)?;
        manifest.meshes.insert(key, digest);
    }
    keys.sort();
    manifest.groups.insert(identity, keys);
    manifest.models.insert(model.to_owned());
    Ok(true)
}
fn collect_glb(bytes: &[u8], groups: &mut BTreeMap<String, (String, Vec<Geometry>)>) -> Result<()> {
    let glb = gltf::Gltf::from_slice(bytes)?;
    let buffer = glb
        .blob
        .as_deref()
        .context("world GLB has no embedded geometry buffer")?;
    for node in glb.nodes() {
        let Some((index, model)) = node.name().and_then(|name| name.split_once('_')) else {
            continue;
        };
        if index.strip_prefix('S').is_none_or(|digits| {
            digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            continue;
        }
        let Some(mesh) = node.mesh() else { continue };
        if mesh.primitives().count() > 64 {
            continue;
        }
        let model = model.to_ascii_lowercase();
        if model.is_empty()
            || !model
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_#".contains(&byte))
        {
            continue;
        }
        let mut parts = Vec::new();
        for primitive in mesh.primitives() {
            let extras: serde_json::Value = primitive
                .extras()
                .as_ref()
                .map(|value| serde_json::from_str(value.get()))
                .transpose()?
                .unwrap_or_default();
            if primitive.mode() != gltf::mesh::Mode::Triangles
                || extras.get("rgpre_geometry").is_some()
            {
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
            if geometry.positions.is_empty() || geometry.validate().is_err() {
                parts.clear();
                break;
            }
            parts.push(geometry);
        }
        if parts.is_empty() {
            continue;
        }
        if model == "barrel"
            && (parts.len() != 2
                || parts
                    .iter()
                    .filter(|part| super::cooperage::source_part(part, true))
                    .count()
                    != 1
                || parts
                    .iter()
                    .filter(|part| super::cooperage::source_part(part, false))
                    .count()
                    != 1)
        {
            continue;
        }
        let mut keys = parts
            .iter()
            .map(|geometry| geometry.model_key(&model))
            .collect::<Result<Vec<_>>>()?;
        keys.sort();
        if keys.windows(2).any(|pair| pair[0] == pair[1]) {
            continue;
        }
        let identity = blake3::hash(keys.join(":").as_bytes()).to_hex().to_string();
        groups.entry(identity).or_insert((model, parts));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_primitive_cannot_reuse_an_incompatible_material_assignment() {
        let folder =
            std::env::temp_dir().join(format!("cyrus-pack-variant-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let material = serde_json::json!({
            "rows": [[0.,0.,0.,0.,0.,1.,0.,0.,1.,1.,1.],
                     [1.,0.,0.,0.,0.,1.,1.,0.,1.,1.,1.],
                     [0.,1.,0.,0.,0.,1.,0.,1.,1.,1.,1.]],
            "dimensions": [1,1], "color": [255,255,255,255],
            "normal": [128,128,255,255],
        });
        let output = serde_json::json!({
            "revision": super::super::cooperage::REVISION,
            "materials": {"first": material.clone(), "second": material},
        });
        std::fs::write(
            folder.join("fixture.json"),
            serde_json::to_vec(&output).unwrap(),
        )
        .unwrap();
        let upstream = UpstreamModel::read(&folder, "fixture").unwrap();
        let first = Geometry {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            indices: vec![0, 1, 2],
        };
        let second = Geometry {
            positions: vec![[0., 0., 1.], [1., 0., 1.], [0., 1., 1.]],
            indices: vec![0, 1, 2],
        };
        let mut manifest = Manifest {
            version: 5,
            models: Default::default(),
            install: Default::default(),
            meshes: Default::default(),
            groups: Default::default(),
        };
        assert!(
            bind_model(
                &folder,
                &mut manifest,
                "a".repeat(64),
                "fixture",
                &[
                    Geometry {
                        positions: first.positions.clone(),
                        indices: first.indices.clone(),
                    },
                    second,
                ],
                &upstream
            )
            .unwrap()
        );
        let before = serde_json::to_vec(&manifest).unwrap();
        assert!(
            !bind_model(
                &folder,
                &mut manifest,
                "b".repeat(64),
                "fixture",
                &[first],
                &upstream
            )
            .unwrap()
        );
        assert_eq!(before, serde_json::to_vec(&manifest).unwrap());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn cached_artifacts_reuse_decoding_but_reject_changed_disk_bytes() {
        let source = Geometry {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
        };
        let refined = Refined {
            parts: Vec::new(),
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
            version: 5,
            models: ["barrel".to_owned()].into(),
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
    fn previous_coordinate_frame_pack_requires_regeneration() {
        let folder =
            std::env::temp_dir().join(format!("cyrus-pack-old-frame-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let manifest = Manifest {
            version: 4,
            install: Default::default(),
            meshes: [("a".repeat(64), "b".repeat(64))].into(),
            groups: Default::default(),
            models: ["pump".to_owned()].into(),
        };
        std::fs::write(
            folder.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let error = Manifest::load(&folder).err().unwrap().to_string();
        assert!(error.contains("incomplete or unsupported model pack"));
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
        let upstream = UpstreamModel::read(Path::new(&upstream_folder), "barrel").unwrap();
        let mut manifest = Manifest {
            version: 5,
            models: ["barrel".to_owned()].into(),
            install: install.root,
            meshes: BTreeMap::new(),
            groups: BTreeMap::new(),
        };
        let mut sources = BTreeMap::new();
        collect_glb(&world.glb, &mut sources).unwrap();
        for (identity, (model, parts)) in sources {
            if model == "barrel" {
                bind_model(&folder, &mut manifest, identity, &model, &parts, &upstream).unwrap();
            }
        }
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
            version: 5,
            models: ["barrel".to_owned()].into(),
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
            version: 5,
            models: ["barrel".to_owned()].into(),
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
