//! Textured actor frame-source models, prepared for the shared GLB loader.
use anyhow::Context;
use rgpre::{
    gltf::{TextureCache, convert_positioned_models_to_gltf, to_glb},
    import::{FileType, palette::Palette, registry::Registry, rgm, rob::RobIndex},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Validated actor GLBs reused only within one immutable source request.
/// The byte limit bounds retained media; eviction changes work, never outputs.
pub(crate) struct ActorModelCache {
    entries: BTreeMap<[u8; 32], Vec<u8>>,
    bytes: usize,
    limit: usize,
    #[cfg(test)]
    pub(crate) hits: usize,
}

impl Default for ActorModelCache {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            bytes: 0,
            limit: 32 * 1024 * 1024,
            #[cfg(test)]
            hits: 0,
        }
    }
}

impl ActorModelCache {
    fn publish(
        &mut self,
        key: [u8; 32],
        path: &Path,
        output: &mut dyn crate::preparation::Output,
        build: impl FnOnce() -> anyhow::Result<(Vec<u8>, bool)>,
    ) -> anyhow::Result<()> {
        if let Some(bytes) = self.entries.get(&key) {
            output.publish(path, bytes)?;
            #[cfg(test)]
            {
                self.hits += 1;
            }
            return Ok(());
        }
        let (bytes, reusable) = build()?;
        output.publish(path, &bytes)?;
        if reusable && bytes.len() <= self.limit {
            while self.bytes + bytes.len() > self.limit {
                let (_, removed) = self
                    .entries
                    .pop_first()
                    .expect("retained bytes have an entry");
                self.bytes -= removed.len();
            }
            self.bytes += bytes.len();
            self.entries.insert(key, bytes);
        }
        Ok(())
    }
}

pub(crate) fn model_key(
    name: &str,
    model: &rgpre::import::model3d::Model3DFile,
    palette: &Palette,
    zero_flags: bool,
) -> anyhow::Result<[u8; 32]> {
    let mut hash = blake3::Hasher::new();
    // Positioned-model GLBs contain only the base pose. Animation tables and
    // later poses are prepared separately, never read by this static exporter.
    hash.update(&serde_json::to_vec(&(
        name,
        &model.header,
        &model.version,
        &model.face_data,
        &model.vertex_coords,
        &model.face_normals,
        &model.normal_indices,
        &model.vertex_normals,
        zero_flags,
    ))?);
    for colour in &palette.colors {
        hash.update(colour);
    }
    Ok(*hash.finalize().as_bytes())
}

// Independent export inputs, as in the other preparation entry points.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    map: &rgm::RgmFile,
    placed: &[rgm::PositionedModel],
    registry: &Registry,
    palette: &Palette,
    textures: &mut TextureCache,
    out: &Path,
    output: &mut dyn crate::preparation::Output,
    weapons: &crate::animation_export::WeaponModels,
    mut cache: Option<&mut ActorModelCache>,
) -> anyhow::Result<BTreeMap<String, f32>> {
    let metadata = rgm::export_rgm_metadata_json(map, None);
    let actors = metadata["actors"]
        .as_array()
        .context("actor models: missing actors")?;
    let mut nonzero_archive_flags = BTreeSet::new();
    for entry in registry
        .files
        .values()
        .filter(|entry| entry.file_type == FileType::Rob)
    {
        let bytes = entry.data.as_deref().with_context(|| {
            format!(
                "actor draw flags: archive bytes absent: {}",
                entry.path.display()
            )
        })?;
        let archive = RobIndex::read(&mut std::io::Cursor::new(bytes))
            .with_context(|| format!("actor draw flags: {}", entry.path.display()))?;
        nonzero_archive_flags.extend(
            archive
                .segments
                .iter()
                .filter(|segment| segment.segment_attribs != 0)
                .map(|segment| segment.name().to_ascii_uppercase()),
        );
    }
    let mut names = BTreeSet::new();
    let mut initialized = BTreeMap::<(String, Option<u16>), bool>::new();
    let mut player_names = BTreeSet::new();
    for actor in actors {
        let actor_name = actor["script_name"].as_str().unwrap_or("unnamed actor");
        let Some(entries) = actor["raan_entries"].as_array() else {
            anyhow::ensure!(actor_name != "CYRUS", "CYRUS: missing frame sources");
            continue;
        };
        let texture_set = crate::animation::actor_texture_set(actor)?;
        let retains_initialized_flags = retains_initialized_flags(actor, &nonzero_archive_flags)?;
        for entry in entries {
            let path = entry["file_path"]
                .as_str()
                .with_context(|| format!("{actor_name}: missing frame-source path"))?;
            let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let name = filename.rsplit_once('.').map_or(filename, |(name, _)| name);
            anyhow::ensure!(
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "{actor_name}: invalid frame-source name {name:?}"
            );
            let name = name.to_ascii_uppercase();
            if actor_name == "CYRUS" {
                player_names.insert(name.clone());
            }
            initialized
                .entry((name.clone(), texture_set))
                .and_modify(|known| *known &= retains_initialized_flags)
                .or_insert(retains_initialized_flags);
            names.insert((name, texture_set));
        }
    }
    // Placed multi-frame models can supply ShowFrame without a separate actor
    // frame table. They need the same standalone resource as RAAN sources when
    // a restored pose or later model switch selects their installed geometry.
    names.extend(
        crate::animation_export::placed_frame_sources(map, &metadata)
            .into_iter()
            .map(|name| (name, None)),
    );
    // Weapon items draw with their own textures, like an actor frame source without a skin.
    names.extend(weapons.names.iter().map(|name| (name.clone(), None)));
    let directory = out.with_extension("player-models");
    let mut radii = BTreeMap::new();
    for (name, texture_set) in names {
        let model = if weapons.names.contains(&name) {
            std::borrow::Cow::Owned(
                crate::animation_export::archive_model(&name, registry, weapons.archive.as_deref())
                    .with_context(|| format!("weapon model {name}"))?,
            )
        } else {
            crate::animation_export::resolve_model(&name, placed, registry)
                .with_context(|| format!("actor model {name}"))?
        };
        if player_names.contains(&name) {
            radii.insert(name.clone(), model.header.radius as f32 / 256.0);
        }
        let mut model = model.into_owned();
        if let Some(set) = texture_set {
            rgm::apply_texture_override(&mut model, set);
        }
        let model = rgm::PositionedModel {
            model,
            transform: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ],
            model_name: name.clone(),
            source_id: None,
            render_attributes: None,
            flat: None,
        };
        let zero_flags = !weapons.names.contains(&name)
            && initialized.get(&(name.clone(), texture_set)) == Some(&true);
        let path = directory.join(crate::animation::frame_source_file(&name, texture_set));
        let texture_refs = model
            .model
            .face_data
            .iter()
            .filter_map(|face| match face.texture_data {
                rgpre::import::model3d::TextureData::Texture {
                    texture_id,
                    image_id,
                } => Some((texture_id, image_id)),
                rgpre::import::model3d::TextureData::SolidColor(_) => None,
            })
            .collect::<BTreeSet<_>>();
        let reusable = |textures: &TextureCache| {
            !map.flat_records()
                .any(|flat| texture_refs.contains(&(flat.archive_id, flat.image_id)))
                && !textures
                    .missing_requests()
                    .keys()
                    .any(|key| texture_refs.contains(key))
        };
        let key = if cache.is_some() && reusable(textures) {
            Some(
                model_key(&name, &model.model, palette, zero_flags).with_context(|| {
                    format!("actor model {name} texture set {texture_set:?}: media identity")
                })?,
            )
        } else {
            None
        };
        let build = || {
            let bytes =
                model_glb(model, &name, palette, textures, zero_flags).with_context(|| {
                    format!("actor model {name} texture set {texture_set:?}: GLB export")
                })?;
            Ok((bytes, reusable(textures)))
        };
        if let (Some(cache), Some(key)) = (cache.as_deref_mut(), key) {
            cache.publish(key, &path, output, build)?;
        } else {
            output.publish(&path, &build()?.0)?;
        }
    }
    Ok(radii)
}

fn model_glb(
    model: rgm::PositionedModel,
    name: &str,
    palette: &Palette,
    textures: &mut TextureCache,
    zero_flags: bool,
) -> anyhow::Result<Vec<u8>> {
    let (mut root, buffer) =
        convert_positioned_models_to_gltf(&[model], &[], Some(palette), Some(textures), false)?;
    if zero_flags {
        for node in &mut root.nodes {
            if node.name.as_deref() == Some(name) {
                let mut extras: serde_json::Value = serde_json::from_str(
                    node.extras
                        .as_ref()
                        .context("actor render node extras absent")?
                        .get(),
                )?;
                extras["cyrus_actor_render"] = serde_json::json!({"version": 1, "draw_flags": 0});
                node.extras = Some(serde_json::value::to_raw_value(&extras)?);
            }
        }
    }
    Ok(to_glb(&root, &buffer)?)
}

/// Resolve zero flags only when initialization and every possible first-model ROB match agree.
/// A nonzero archive match needs authoritative archive selection, rather than a guessed default.
/// https://github.com/michidk/redguard-preservation/blob/main/docs/engine/model-lighting.md#draw-flag-ownership
fn retains_initialized_flags(
    actor: &serde_json::Value,
    nonzero_archive_flags: &BTreeSet<String>,
) -> anyhow::Result<bool> {
    if actor["model_load_path"] != "animation_table" {
        return Ok(false);
    }
    let Some(first) = actor["raan_entries"]
        .as_array()
        .and_then(|entries| entries.first())
    else {
        return Ok(false);
    };
    let path = first["file_path"].as_str().with_context(|| {
        format!(
            "actor {}: first frame-source path absent",
            actor["script_name"]
        )
    })?;
    Ok(!nonzero_archive_flags.contains(&crate::animation::model_key(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_actor_media_still_publishes_and_respects_the_byte_budget() -> anyhow::Result<()> {
        let mut cache = ActorModelCache {
            limit: 3,
            ..Default::default()
        };
        let mut output = BTreeMap::<String, Vec<u8>>::new();
        cache.publish([1; 32], Path::new("first.glb"), &mut output, || {
            Ok((vec![1, 2], true))
        })?;
        cache.publish([1; 32], Path::new("second.glb"), &mut output, || {
            anyhow::bail!("unexpected reconversion")
        })?;
        assert_eq!(output["first.glb"], output["second.glb"]);
        cache.publish([2; 32], Path::new("third.glb"), &mut output, || {
            Ok((vec![3, 4], true))
        })?;
        assert!(cache.bytes <= cache.limit);
        assert_eq!(output["third.glb"], vec![3, 4]);
        assert!(
            cache
                .publish([2; 32], Path::new("../invalid.glb"), &mut output, || Ok((
                    vec![],
                    true
                )))
                .is_err()
        );
        cache.publish([3; 32], Path::new("fallback.glb"), &mut output, || {
            Ok((vec![5], false))
        })?;
        cache.publish([3; 32], Path::new("retry.glb"), &mut output, || {
            Ok((vec![6], true))
        })?;
        assert_eq!(
            output["retry.glb"],
            vec![6],
            "fallback diagnostics must be freshly resolved"
        );

        Ok(())
    }

    #[test]
    fn zero_actor_flags_require_all_possible_first_archive_matches_to_agree() {
        let mut actor = serde_json::json!({
            "model_load_path": "animation_table",
            "raan_entries": [{"file_path": "3dart/first.3d"}, {"file_path": "3dart/later.3d"}]
        });
        let mut archives = BTreeSet::from(["LATER".into()]);
        assert!(retains_initialized_flags(&actor, &archives).unwrap());
        archives.insert("FIRST".into());
        assert!(!retains_initialized_flags(&actor, &archives).unwrap());
        actor["model_load_path"] = serde_json::json!("static");
        assert!(!retains_initialized_flags(&actor, &BTreeSet::new()).unwrap());
    }
}
