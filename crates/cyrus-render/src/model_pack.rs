//! Completed local packs replace only rendered static scenery; selection never changes fidelity.
use anyhow::{Result, ensure};
use bevy::{
    asset::RenderAssetUsages,
    camera::primitives::MeshAabb,
    gltf::GltfExtras,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    mesh::{MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat, VertexFormat},
};
pub use cyrus_assets::model_pack::Selection;
use cyrus_assets::model_pack::{Geometry, Refined, Surface};

pub(crate) const UPSTREAM_TINT: MeshVertexAttribute =
    MeshVertexAttribute::new("Model_UpstreamTint", 83012, VertexFormat::Float32x3);

/// In-game selection and generation availability. Browser hosts retain original assets.
#[derive(Resource)]
pub struct ModelPack {
    pub selected: Selection,
    pub available: bool,
    pub problem: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    manifest: Option<cyrus_assets::model_pack::native::Manifest>,
    #[cfg(not(target_arch = "wasm32"))]
    folder: std::path::PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    artifacts: cyrus_assets::model_pack::native::ArtifactCache,
}

impl Default for ModelPack {
    fn default() -> Self {
        Self {
            selected: Selection::Original,
            available: false,
            problem: None,
            #[cfg(not(target_arch = "wasm32"))]
            manifest: None,
            #[cfg(not(target_arch = "wasm32"))]
            folder: cyrus_assets::model_pack::native::directory(),
            #[cfg(not(target_arch = "wasm32"))]
            artifacts: Default::default(),
        }
    }
}

impl ModelPack {
    pub fn select(&mut self, selection: Selection) -> Result<()> {
        ensure!(
            selection == Selection::Original || self.available,
            "generate reworked assets in the launcher first"
        );
        #[cfg(not(target_arch = "wasm32"))]
        cyrus_assets::model_pack::native::save_selection(selection)?;
        self.selected = selection;
        self.problem = None;
        Ok(())
    }

    fn load(&mut self, geometry: &Geometry, model: &str) -> Result<Option<&Refined>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(manifest) = &self.manifest {
            return manifest.read_cached(&self.folder, geometry, model, &mut self.artifacts);
        }
        let _ = (geometry, model);
        Ok(None)
    }

    fn supports(&self, keys: Vec<String>) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(manifest) = &self.manifest {
            return manifest.supports(keys);
        }
        let _ = keys;
        false
    }

    fn supports_model(&self, model: &str) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(manifest) = &self.manifest {
            return manifest.models.contains(model);
        }
        let _ = model;
        false
    }
}

pub(crate) fn register(app: &mut App) {
    let pack = ModelPack::default();
    #[cfg(not(target_arch = "wasm32"))]
    let pack =
        {
            let mut pack = pack;
            use cyrus_assets::model_pack::native;
            if native::directory().join("manifest.json").exists() {
                match native::Manifest::load(&native::directory()) {
                    Ok(manifest) => {
                        pack.available = true;
                        pack.manifest = Some(manifest);
                    }
                    Err(error) => pack.problem = Some(format!("{error:#}")),
                }
            }
            match native::load_selection() {
                Ok(Selection::Reworked) if pack.available => pack.selected = Selection::Reworked,
                Ok(Selection::Reworked) => pack.problem = Some(
                    "Reworked assets are missing. Generate them in the launcher; using Original."
                        .into(),
                ),
                Ok(Selection::Original) => {}
                Err(error) => pack.problem = Some(format!("{error:#}")),
            }
            pack
        };
    app.insert_resource(pack).add_systems(
        Update,
        apply
            .after(crate::fog::SceneModelsReady)
            .before(crate::fog::modern_lighting::ShareMaterials),
    );
}

#[derive(Component)]
pub(crate) struct Replacement {
    original: Handle<Mesh>,
    original_extras: String,
    generated: Handle<Mesh>,
    generated_extras: String,
    selected: Selection,
    vertices: usize,
    original_material: Option<Handle<crate::fog::SceneMaterial>>,
    generated_material: Option<Handle<crate::fog::SceneMaterial>>,
    hidden: bool,
    original_visibility: Option<Visibility>,
    parts: Vec<Entity>,
}

#[derive(Component)]
pub(crate) struct GeneratedPart;

#[derive(Component)]
pub(crate) struct Unchanged;

fn geometry(mesh: &Mesh) -> Result<Geometry> {
    ensure!(
        mesh.primitive_topology() == PrimitiveTopology::TriangleList,
        "model pack: expected triangles"
    );
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        anyhow::bail!("model pack: missing positions")
    };
    Ok(Geometry {
        positions: positions.clone(),
        indices: mesh
            .indices()
            .map(|indices| indices.iter().map(|index| index as u32).collect())
            .unwrap_or_else(|| (0..positions.len() as u32).collect()),
    })
}

fn interpolate<const WIDTH: usize>(
    values: &[[f32; WIDTH]],
    refined: &Refined,
) -> Vec<[f32; WIDTH]> {
    refined
        .vertices
        .iter()
        .map(|vertex| {
            let [first, second] = vertex.source.map(|index| values[index as usize]);
            std::array::from_fn(|axis| {
                first[axis] * (1.0 - vertex.weight) + second[axis] * vertex.weight
            })
        })
        .collect()
}

fn replacement(original: &Mesh, extras: &str, refined: &Refined) -> Result<(Mesh, String)> {
    refined.validate(original.count_vertices())?;
    let mut mesh = original.clone();
    for (attribute, values) in original.attributes() {
        let values = match values {
            VertexAttributeValues::Float32(values) => VertexAttributeValues::Float32(
                refined
                    .vertices
                    .iter()
                    .map(|vertex| {
                        let [first, second] = vertex.source.map(|index| values[index as usize]);
                        first * (1.0 - vertex.weight) + second * vertex.weight
                    })
                    .collect(),
            ),
            VertexAttributeValues::Float32x2(values) => {
                VertexAttributeValues::Float32x2(interpolate(values, refined))
            }
            VertexAttributeValues::Float32x3(values) => {
                VertexAttributeValues::Float32x3(interpolate(values, refined))
            }
            VertexAttributeValues::Float32x4(values) => {
                VertexAttributeValues::Float32x4(interpolate(values, refined))
            }
            _ => anyhow::bail!(
                "model pack: unsupported vertex attribute {}",
                attribute.name
            ),
        };
        mesh.insert_attribute(*attribute, values);
    }
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        refined
            .vertices
            .iter()
            .map(|vertex| vertex.position)
            .collect::<Vec<_>>(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        refined
            .vertices
            .iter()
            .map(|vertex| vertex.normal)
            .collect::<Vec<_>>(),
    );
    mesh.remove_indices();
    if let Some(surface) = &refined.surface {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, surface.uv.clone());
        if !surface.tint.is_empty() {
            mesh.insert_attribute(UPSTREAM_TINT, surface.tint.clone());
            let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
                Some(VertexAttributeValues::Float32x4(colors)) => colors.clone(),
                None => vec![[1.0, 1.0, 1.0, 0.0]; refined.vertices.len()],
                _ => anyhow::bail!("model pack: unsupported source lighting color"),
            };
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_COLOR,
                colors
                    .iter()
                    .zip(&surface.tint)
                    .map(|(color, tint)| {
                        [
                            color[0] * tint[0],
                            color[1] * tint[1],
                            color[2] * tint[2],
                            0.0,
                        ]
                    })
                    .collect::<Vec<_>>(),
            );
        }
        if !surface.normal_rgba.is_empty() {
            mesh.generate_tangents().map_err(|error| {
                anyhow::anyhow!("model pack: upstream normal-map tangents: {error}")
            })?;
        }
    }
    mesh.final_aabb = None;
    let mut extras: serde_json::Value = serde_json::from_str(extras)?;
    let mut polygons = Vec::new();
    let mut face_normals = Vec::new();
    for (index, triangle) in refined.vertices.as_chunks::<3>().0.iter().enumerate() {
        let corners = triangle
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position))
            .collect::<Vec<_>>();
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or_zero()
            .to_array();
        face_normals.extend([normal; 3]);
        polygons.push(serde_json::json!({"vertices": [index * 3, index * 3 + 1, index * 3 + 2], "normal": normal}));
    }
    if original.contains_attribute(crate::animation::ATTRIBUTE_FACE_NORMAL) {
        mesh.insert_attribute(crate::animation::ATTRIBUTE_FACE_NORMAL, face_normals);
    }
    extras["rgpre_admission"]["polygons"] = serde_json::to_value(polygons)?;
    let radius = refined
        .vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position).length())
        .fold(0.0_f32, f32::max);
    let previous = extras["rgpre_admission"]["radius_fixed"]
        .as_u64()
        .unwrap_or_default();
    extras["rgpre_admission"]["radius_fixed"] =
        serde_json::json!(previous.max((radius * 20.0 * 256.0).ceil() as u64));
    if refined.surface.is_some() {
        // Upstream UVs already address the repeating material in normalized units.
        // Original pixel-coordinate metadata no longer describes the replacement.
        if let Some(extras) = extras.as_object_mut() {
            extras.remove("rgpre_texcoords");
        }
    } else if let Some(pixels) = extras
        .get_mut("rgpre_texcoords")
        .and_then(|value| value.get_mut("pixels"))
    {
        let original: Vec<[f32; 2]> = serde_json::from_value(pixels.clone())?;
        ensure!(
            refined.vertices.iter().all(|vertex| vertex
                .source
                .iter()
                .all(|&index| (index as usize) < original.len())),
            "model pack: incomplete texture coordinates"
        );
        *pixels = serde_json::to_value(interpolate(&original, refined))?;
    }
    Ok((mesh, serde_json::to_string(&extras)?))
}

#[derive(Clone)]
struct Candidate {
    entity: Entity,
    mesh: Handle<Mesh>,
    extras: String,
    material: Option<Handle<crate::fog::SceneMaterial>>,
    visibility: Option<Visibility>,
}

struct PreparedReplacement {
    source: Candidate,
    mesh: Option<Mesh>,
    extras: String,
    surface: Option<Surface>,
    material: Option<crate::fog::SceneMaterial>,
    vertices: usize,
    parts: Vec<PreparedReplacement>,
}

fn static_owner(world: &World, mut entity: Entity) -> Option<(Entity, String)> {
    let mut owner = None;
    loop {
        if world
            .get::<crate::persistence::StagedRenderRoot>(entity)
            .is_some()
        {
            return None;
        }
        if let Some(name) = world.get::<Name>(entity)
            && let Some((index, model)) = name.as_str().split_once('_')
            && let Some(digits) = index.strip_prefix('S')
            && !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            owner = Some((entity, model.to_ascii_lowercase()));
        }
        let Some(parent) = world.get::<ChildOf>(entity) else {
            return owner;
        };
        entity = parent.parent();
    }
}

fn prepare_group(
    world: &World,
    pack: &mut ModelPack,
    sources: Vec<Candidate>,
    model: &str,
) -> Result<Option<Vec<PreparedReplacement>>> {
    let meshes = world.resource::<Assets<Mesh>>();
    let mut originals = Vec::new();
    for source in sources {
        let original = meshes
            .get(&source.mesh)
            .ok_or_else(|| anyhow::anyhow!("source mesh is unavailable"))?;
        let geometry = geometry(original)?;
        let extras: serde_json::Value = serde_json::from_str(&source.extras)?;
        if extras.get("rgpre_geometry").is_some() || geometry.validate().is_err() {
            return Ok(None);
        }
        originals.push((source, geometry));
    }
    let keys = originals
        .iter()
        .map(|(_, geometry)| geometry.model_key(model))
        .collect::<Result<Vec<_>>>()?;
    if !pack.supports(keys) {
        return Ok(None);
    }
    let mut prepared = Vec::new();
    for (source, geometry) in originals {
        let refined = pack
            .load(&geometry, model)?
            .ok_or_else(|| anyhow::anyhow!("completed model group has no artifact"))?;
        prepared.push(prepare_part(world, source, refined)?);
    }
    ensure!(
        prepared.iter().any(|part| part.mesh.is_some()),
        "completed model group has no visible upstream geometry"
    );
    Ok(Some(prepared))
}

fn prepare_part(
    world: &World,
    source: Candidate,
    refined: &Refined,
) -> Result<PreparedReplacement> {
    if refined.hidden {
        return Ok(PreparedReplacement {
            extras: source.extras.clone(),
            source,
            mesh: None,
            surface: None,
            material: None,
            vertices: 0,
            parts: Vec::new(),
        });
    }
    ensure!(
        refined.surface.is_some(),
        "upstream remodel has no independent material"
    );
    let meshes = world.resource::<Assets<Mesh>>();
    let original = meshes
        .get(&source.mesh)
        .ok_or_else(|| anyhow::anyhow!("source mesh disappeared"))?;
    let (mesh, extras) = replacement(original, &source.extras, refined)?;
    let material = source
        .material
        .as_ref()
        .and_then(|handle| {
            world
                .resource::<Assets<crate::fog::SceneMaterial>>()
                .get(handle)
        })
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("original material is unavailable"))?;
    let parts = refined
        .parts
        .iter()
        .map(|part| prepare_part(world, source.clone(), part))
        .collect::<Result<Vec<_>>>()?;
    let vertices = mesh.count_vertices() + parts.iter().map(|part| part.vertices).sum::<usize>();
    Ok(PreparedReplacement {
        source,
        mesh: Some(mesh),
        extras,
        surface: refined.surface.clone(),
        material: Some(material),
        vertices,
        parts,
    })
}

fn generated_material(
    world: &mut World,
    surface: Surface,
    material: crate::fog::SceneMaterial,
) -> Handle<crate::fog::SceneMaterial> {
    let sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..default()
    });
    let mut image = Image::new(
        Extent3d {
            width: surface.dimensions[0],
            height: surface.dimensions[1],
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        surface.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = sampler.clone();
    let image = world.resource_mut::<Assets<Image>>().add(image);
    let normal = if surface.normal_rgba.is_empty() {
        None
    } else {
        let mut normal = Image::new(
            Extent3d {
                width: surface.dimensions[0],
                height: surface.dimensions[1],
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            surface.normal_rgba,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        );
        normal.sampler = sampler;
        Some(world.resource_mut::<Assets<Image>>().add(normal))
    };
    let mut material = crate::fog::remodeled_material(&material, image, normal);
    if surface.both_sides {
        material.base.cull_mode = None;
    }
    world
        .resource_mut::<Assets<crate::fog::SceneMaterial>>()
        .add(material)
}

fn spawn_part(world: &mut World, part: PreparedReplacement, parent: Entity) -> Entity {
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(part.mesh.expect("visible material part was validated"));
    let material = generated_material(
        world,
        part.surface.expect("material part has its surface"),
        part.material.expect("source material was prepared"),
    );
    let layers = crate::fog::model_render_layers(world, parent);
    let entity = world
        .spawn((
            GeneratedPart,
            crate::fog::PreparedModel,
            Mesh3d(mesh),
            MeshMaterial3d(material),
            GltfExtras { value: part.extras },
            Transform::IDENTITY,
            Visibility::Hidden,
            ChildOf(parent),
        ))
        .id();
    if let Some(layers) = layers {
        world.entity_mut(entity).insert(layers);
    }
    entity
}

fn update_selection(world: &mut World, entity: Entity, selection: Selection) {
    let Some(current) = world.get::<Replacement>(entity) else {
        return;
    };
    let (mesh, extras, material) = match selection {
        Selection::Original => (
            current.original.clone(),
            current.original_extras.clone(),
            current.original_material.clone(),
        ),
        Selection::Reworked => (
            current.generated.clone(),
            current.generated_extras.clone(),
            current.generated_material.clone(),
        ),
    };
    let visibility = current.hidden.then_some(match selection {
        Selection::Original => current.original_visibility,
        Selection::Reworked => Some(Visibility::Hidden),
    });
    let parts = current.parts.clone();
    for part in parts {
        world
            .entity_mut(part)
            .insert(if selection == Selection::Original {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            });
    }
    let bounds = world
        .resource::<Assets<Mesh>>()
        .get(&mesh)
        .and_then(Mesh::get_aabb);
    let mut target = world.entity_mut(entity);
    target.insert((Mesh3d(mesh), GltfExtras { value: extras }));
    if let Some(material) = material {
        target.insert(MeshMaterial3d(material));
    }
    if let Some(visibility) = visibility {
        if let Some(visibility) = visibility {
            target.insert(visibility);
        } else {
            target.remove::<Visibility>();
        }
    }
    if let Some(bounds) = bounds {
        target.insert(bounds);
    }
    if let Some(mut current) = target.get_mut::<Replacement>() {
        current.selected = selection;
    }
}

pub(crate) fn apply(world: &mut World) {
    if world.resource::<ModelPack>().selected == Selection::Original
        && !world.is_resource_changed::<ModelPack>()
    {
        return;
    }
    world.resource_scope(|world, mut pack: Mut<ModelPack>| {
        let mut query = world.query_filtered::<(Entity, &Mesh3d, &GltfExtras, Option<&Replacement>), (With<crate::fog::PreparedModel>, Without<Unchanged>, Without<GeneratedPart>)>();
        let mut groups = std::collections::BTreeMap::<Entity, Vec<Candidate>>::new();
        let mut switch = Vec::new();
        let mut unchanged = Vec::new();
        let mut allocated = 0_usize;
        for (entity, mesh, extras, current) in query.iter(world) {
            if let Some(current) = current {
                allocated += current.vertices;
                if current.selected != pack.selected && static_owner(world, entity).is_some() { switch.push(entity); }
                continue;
            }
            if pack.selected == Selection::Original { continue; }
            let Some((owner, model)) = static_owner(world, entity) else { continue };
            if !pack.supports_model(&model) { unchanged.push(entity); continue; }
            groups.entry(owner).or_default().push(Candidate {
                entity, mesh: mesh.0.clone(), extras: extras.value.clone(),
                material: world.get::<MeshMaterial3d<crate::fog::SceneMaterial>>(entity).map(|material| material.0.clone()),
                visibility: world.get::<Visibility>(entity).copied(),
            });
        }
        for entity in switch { update_selection(world, entity, pack.selected); }
        for entity in unchanged { world.entity_mut(entity).insert(Unchanged); }
        let mut pending = std::collections::BTreeSet::new();
        let mut unprepared = world.query_filtered::<Entity, (With<Mesh3d>, With<GltfExtras>, Without<crate::fog::PreparedModel>)>();
        for entity in unprepared.iter(world) {
            if let Some((owner, _)) = static_owner(world, entity) { pending.insert(owner); }
        }
        let mut remaining = 1_000_000_usize.saturating_sub(allocated);
        for (owner, mut sources) in groups.into_iter().filter(|(owner, _)| !pending.contains(owner)).take(4) {
            let Some((_, model)) = static_owner(world, owner) else { continue };
            for source in &mut sources {
                crate::fog::modern_lighting::retain_own_material(world, source.entity);
                source.material = world.get::<MeshMaterial3d<crate::fog::SceneMaterial>>(source.entity).map(|material| material.0.clone());
            }
            let entities: Vec<_> = sources.iter().map(|source| source.entity).collect();
            let prepared = match prepare_group(world, &mut pack, sources, &model) {
                Ok(Some(prepared)) if prepared.iter().map(|part| part.vertices).sum::<usize>() <= remaining => prepared,
                result => {
                    let problem = match result {
                        Err(error) => Some(format!("{model} {owner:?}: {error:#}; retaining the whole Original model.")),
                        Ok(Some(_)) => Some("Scene remodel budget reached; remaining models retain Original.".into()),
                        Ok(None) => None,
                    };
                    if let Some(problem) = problem { pack.problem = Some(problem); }
                    for entity in entities { world.entity_mut(entity).insert(Unchanged); }
                    continue;
                }
            };
            for prepared in prepared {
                let hidden = prepared.mesh.is_none();
                let original = prepared.source.mesh.clone();
                let generated = prepared.mesh.map(|mesh| world.resource_mut::<Assets<Mesh>>().add(mesh)).unwrap_or_else(|| original.clone());
                let generated_material = if let (Some(surface), Some(material)) = (prepared.surface, prepared.material) {
                    Some(generated_material(world, surface, material))
                } else { None };
                let entity = prepared.source.entity;
                let parts = prepared.parts.into_iter().map(|part| spawn_part(world, part, entity)).collect();
                remaining -= prepared.vertices;
                info!("Upstream {model} {owner:?}: {} render vertices; hidden source layer: {hidden}; scanned material bound: {}",
                    prepared.vertices, generated_material.is_some());
                world.entity_mut(entity).insert(Replacement {
                    parts,
                    original, original_extras: prepared.source.extras,
                    generated, generated_extras: prepared.extras,
                    selected: Selection::Original, vertices: prepared.vertices,
                    original_material: prepared.source.material, generated_material,
                    hidden, original_visibility: prepared.source.visibility,
                });
                update_selection(world, entity, Selection::Reworked);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn material_fixture(source: &Geometry) -> Refined {
        Refined {
            parts: Vec::new(),
            vertices: source
                .indices
                .iter()
                .map(|&index| cyrus_assets::model_pack::Vertex {
                    position: (Vec3::from_array(source.positions[index as usize]) + Vec3::Z * 0.1)
                        .to_array(),
                    normal: [0.0, 0.0, 1.0],
                    source: [index; 2],
                    weight: 0.0,
                })
                .collect(),
            hidden: false,
            surface: Some(Surface {
                both_sides: false,
                dimensions: [2, 2],
                rgba: vec![100; 16],
                normal_rgba: [128, 128, 255, 128].repeat(4),
                uv: vec![[-0.2, 0.0], [1.2, 0.0], [1.2, 1.0]],
                tint: vec![[0.75; 3]; 3],
            }),
        }
    }

    fn source() -> Geometry {
        Geometry {
            positions: vec![
                [-1., 0., 0.],
                [0., 0., 0.2],
                [1., 0., 0.],
                [-1., 1., 0.],
                [0., 1., 0.2],
                [1., 1., 0.],
            ],
            indices: vec![0, 1, 3, 1, 4, 3, 1, 2, 4, 2, 5, 4],
        }
    }

    #[test]
    fn unavailable_pack_cannot_be_selected() {
        let mut pack = ModelPack::default();
        assert!(pack.select(Selection::Reworked).is_err());
        assert_eq!(pack.selected, Selection::Original);
    }

    #[test]
    fn replacement_interpolates_attributes_and_refreshes_clipping() {
        let source = source();
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, source.positions.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0., 1.]; source.positions.len()]);
        mesh.insert_indices(bevy::mesh::Indices::U32(source.indices.clone()));
        let refined = Refined {
            parts: Vec::new(),
            vertices: source
                .indices
                .iter()
                .cycle()
                .take(source.indices.len() * 4)
                .map(|&index| cyrus_assets::model_pack::Vertex {
                    position: source.positions[index as usize],
                    normal: [0.0, 0.0, 1.0],
                    source: [index, 0],
                    weight: 0.5,
                })
                .collect(),
            surface: None,
            hidden: false,
        };
        let extras = serde_json::json!({"rgpre_admission":{"version":1,"radius_fixed":100,"polygons":[]},"rgpre_texcoords":{"pixels":vec![[1.,2.]; source.positions.len()]}}).to_string();
        let (generated, extras) = replacement(&mesh, &extras, &refined).unwrap();
        assert_eq!(generated.count_vertices(), source.indices.len() * 4);
        assert_eq!(mesh.count_vertices(), source.positions.len());
        assert!(generated.indices().is_none());
        let extras: serde_json::Value = serde_json::from_str(&extras).unwrap();
        assert_eq!(
            extras["rgpre_admission"]["polygons"]
                .as_array()
                .unwrap()
                .len(),
            source.indices.len() * 4 / 3
        );
        assert_eq!(
            extras["rgpre_texcoords"]["pixels"]
                .as_array()
                .unwrap()
                .len(),
            generated.count_vertices()
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn completed_pack_switches_live_mesh_and_restores_original() {
        exercise_pack_switch("barrel", false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn multi_material_non_barrel_pack_switches_all_parts_and_restores_original() {
        exercise_pack_switch("mkcrate1", true);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn exercise_pack_switch(model: &str, with_parts: bool) {
        use cyrus_assets::model_pack::native::Manifest;
        let source = Geometry {
            positions: vec![[-1.6, -1.6, -1.4], [1.6, 1.6, 1.4], [1.6, -1.6, 1.4]],
            indices: vec![0, 1, 2],
        };
        let mut refined = material_fixture(&source);
        if with_parts {
            refined.parts.push(material_fixture(&source));
        }
        let expected_uv = refined.surface.as_ref().unwrap().uv.clone();
        let key = source.model_key(model).unwrap();
        assert_ne!(key, source.model_key("unrelated").unwrap());
        let bytes = serde_json::to_vec(&refined).unwrap();
        let caps = Geometry {
            positions: vec![[-1.2, -1.6, -1.0], [1.2, 1.6, 1.0], [1.2, -1.6, 1.0]],
            indices: vec![0, 1, 2],
        };
        let caps_key = caps.model_key(model).unwrap();
        let caps_bytes = serde_json::to_vec(&material_fixture(&caps)).unwrap();
        let digest = blake3::hash(&bytes).to_hex().to_string();
        let caps_digest = blake3::hash(&caps_bytes).to_hex().to_string();
        let folder =
            std::env::temp_dir().join(format!("cyrus-pack-live-{model}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{digest}.json")), &bytes).unwrap();
        std::fs::write(folder.join(format!("{caps_digest}.json")), &caps_bytes).unwrap();
        let manifest = Manifest {
            version: 4,
            models: [model.to_owned()].into(),
            install: Default::default(),
            groups: [(key.clone(), vec![key.clone(), caps_key.clone()])].into(),
            meshes: [(key, digest), (caps_key.clone(), caps_digest.clone())].into(),
        };
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, source.positions);
        mesh.insert_indices(bevy::mesh::Indices::U32(source.indices));
        let mut assets = Assets::default();
        let original = assets.add(mesh);
        let mut cap_mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        cap_mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, caps.positions);
        cap_mesh.insert_indices(bevy::mesh::Indices::U32(caps.indices));
        let original_caps = assets.add(cap_mesh);
        let mut images = Assets::default();
        let original_image = images.add(Image::default());
        let mut materials = Assets::default();
        let original_material =
            materials.add(crate::fog::fixture_model_material(original_image.clone()));
        let extras = r#"{"rgpre_admission":{"version":1,"radius_fixed":100,"polygons":[]}}"#;
        let mut app = App::new();
        app.insert_resource(assets)
            .insert_resource(images)
            .insert_resource(materials)
            .init_resource::<cyrus_game::fidelity::Fidelity>()
            .insert_resource(ModelPack {
                available: true,
                manifest: Some(manifest),
                folder: folder.clone(),
                ..Default::default()
            })
            .add_systems(Update, apply);
        let root = app
            .world_mut()
            .spawn(Name::new(format!("S000_{model}")))
            .id();
        let caps_entity = app
            .world_mut()
            .spawn((
                ChildOf(root),
                Mesh3d(original_caps.clone()),
                MeshMaterial3d(original_material.clone()),
                crate::fog::PreparedModel,
                GltfExtras {
                    value: extras.into(),
                },
                Visibility::Inherited,
            ))
            .id();
        let entity = app
            .world_mut()
            .spawn((
                ChildOf(root),
                Mesh3d(original.clone()),
                MeshMaterial3d(original_material.clone()),
                crate::fog::PreparedModel,
                GltfExtras {
                    value: extras.into(),
                },
            ))
            .id();
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, original);
        for area in cyrus_game::fidelity::Area::ALL {
            app.world_mut()
                .resource_mut::<cyrus_game::fidelity::Fidelity>()
                .set(area, cyrus_game::fidelity::Mode::Modern);
        }
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, original);
        app.world_mut().resource_mut::<ModelPack>().selected = Selection::Reworked;
        app.world_mut()
            .entity_mut(caps_entity)
            .remove::<crate::fog::PreparedModel>();
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, original);
        assert!(app.world().get::<Replacement>(entity).is_none());
        app.world_mut()
            .entity_mut(caps_entity)
            .insert(crate::fog::PreparedModel);
        app.update();
        let generated = app.world().get::<Mesh3d>(entity).unwrap().0.clone();
        assert_ne!(generated, original);
        assert_eq!(
            app.world().get::<Visibility>(caps_entity),
            Some(&Visibility::Inherited)
        );
        assert_ne!(
            app.world().get::<Mesh3d>(caps_entity).unwrap().0,
            original_caps
        );
        let additional = app
            .world()
            .get::<Replacement>(entity)
            .unwrap()
            .parts
            .clone();
        assert_eq!(additional.len(), usize::from(with_parts));
        for part in &additional {
            assert_eq!(app.world().get::<ChildOf>(*part).unwrap().parent(), entity);
            assert_eq!(
                app.world().get::<Visibility>(*part),
                Some(&Visibility::Inherited)
            );
        }
        let generated_material = app
            .world()
            .get::<MeshMaterial3d<crate::fog::SceneMaterial>>(entity)
            .unwrap()
            .0
            .clone();
        assert_ne!(generated_material, original_material);
        let material = app
            .world()
            .resource::<Assets<crate::fog::SceneMaterial>>()
            .get(&generated_material)
            .unwrap();
        let atlas = material.base.base_color_texture.as_ref().unwrap();
        assert_ne!(atlas, &original_image);
        let image = app.world().resource::<Assets<Image>>().get(atlas).unwrap();
        assert_eq!([image.width(), image.height()], [2, 2]);
        let normal = material.base.normal_map_texture.as_ref().unwrap();
        assert!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&generated)
                .unwrap()
                .contains_attribute(Mesh::ATTRIBUTE_TANGENT)
        );
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&generated)
                .unwrap()
                .attribute(UPSTREAM_TINT),
            Some(&VertexAttributeValues::Float32x3(vec![[0.75; 3]; 3]))
        );
        assert!(material.base.flip_normal_map_y);
        let normal = app.world().resource::<Assets<Image>>().get(normal).unwrap();
        assert_eq!(normal.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(
            normal.data.as_deref(),
            Some([128, 128, 255, 128].repeat(4).as_slice())
        );
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&generated)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_UV_0),
            Some(&VertexAttributeValues::Float32x2(expected_uv))
        );
        let generated_extras: serde_json::Value =
            serde_json::from_str(&app.world().get::<GltfExtras>(entity).unwrap().value).unwrap();
        assert!(
            generated_extras.get("rgpre_texcoords").is_none(),
            "the Faithful clipper must consume normalized upstream UVs without source-pixel scaling"
        );
        for area in cyrus_game::fidelity::Area::ALL {
            assert_eq!(
                app.world()
                    .resource::<cyrus_game::fidelity::Fidelity>()
                    .mode(area),
                cyrus_game::fidelity::Mode::Modern
            );
            app.world_mut()
                .resource_mut::<cyrus_game::fidelity::Fidelity>()
                .set(area, cyrus_game::fidelity::Mode::Faithful);
        }
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, generated);
        assert!(app.world().resource::<Assets<Mesh>>().contains(&original));
        app.world_mut().resource_mut::<ModelPack>().selected = Selection::Original;
        app.update();
        for part in &additional {
            assert_eq!(
                app.world().get::<Visibility>(*part),
                Some(&Visibility::Hidden)
            );
        }
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, original);
        assert_eq!(
            app.world().get::<Mesh3d>(caps_entity).unwrap().0,
            original_caps
        );
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<crate::fog::SceneMaterial>>(entity)
                .unwrap()
                .0,
            original_material
        );
        assert_eq!(app.world().get::<GltfExtras>(entity).unwrap().value, extras);
        assert_eq!(
            app.world().get::<Visibility>(caps_entity),
            Some(&Visibility::Inherited)
        );
        app.world_mut().resource_mut::<ModelPack>().selected = Selection::Reworked;
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, generated);
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<crate::fog::SceneMaterial>>(entity)
                .unwrap()
                .0,
            generated_material
        );
        let meshes_before = app.world().resource::<Assets<Mesh>>().len();
        std::fs::write(folder.join(format!("{caps_digest}.json")), b"corrupt").unwrap();
        let rejected_root = app
            .world_mut()
            .spawn(Name::new(format!("S001_{model}")))
            .id();
        let rejected_body = app
            .world_mut()
            .spawn((
                ChildOf(rejected_root),
                Mesh3d(original.clone()),
                MeshMaterial3d(original_material.clone()),
                crate::fog::PreparedModel,
                GltfExtras {
                    value: extras.into(),
                },
                Visibility::Inherited,
            ))
            .id();
        let rejected_caps = app
            .world_mut()
            .spawn((
                ChildOf(rejected_root),
                Mesh3d(original_caps.clone()),
                MeshMaterial3d(original_material.clone()),
                crate::fog::PreparedModel,
                GltfExtras {
                    value: extras.into(),
                },
                Visibility::Inherited,
            ))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<Mesh3d>(rejected_body).unwrap().0,
            original
        );
        assert_eq!(
            app.world().get::<Visibility>(rejected_caps),
            Some(&Visibility::Inherited)
        );
        assert!(app.world().get::<Replacement>(rejected_body).is_none());
        assert!(app.world().resource::<ModelPack>().problem.is_some());
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), meshes_before);
        std::fs::write(folder.join(format!("{caps_digest}.json")), caps_bytes).unwrap();
        app.world_mut()
            .get_mut::<Replacement>(entity)
            .unwrap()
            .vertices = 1_000_000;
        let budget_root = app
            .world_mut()
            .spawn(Name::new(format!("S002_{model}")))
            .id();
        let budget_body = app
            .world_mut()
            .spawn((
                ChildOf(budget_root),
                Mesh3d(original.clone()),
                MeshMaterial3d(original_material.clone()),
                crate::fog::PreparedModel,
                GltfExtras {
                    value: extras.into(),
                },
                Visibility::Inherited,
            ))
            .id();
        let budget_caps = app
            .world_mut()
            .spawn((
                ChildOf(budget_root),
                Mesh3d(original_caps),
                MeshMaterial3d(original_material),
                crate::fog::PreparedModel,
                GltfExtras {
                    value: extras.into(),
                },
                Visibility::Inherited,
            ))
            .id();
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(budget_body).unwrap().0, original);
        assert_eq!(
            app.world().get::<Visibility>(budget_caps),
            Some(&Visibility::Inherited)
        );
        assert!(app.world().get::<Replacement>(budget_body).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn installed_generated_pack_matches_prepared_render_geometry() {
        let Some(folder) = std::env::var_os("CYRUS_REWORKED_TEST_PACK") else {
            eprintln!("skipped: no generated model pack (set CYRUS_REWORKED_TEST_PACK)");
            return;
        };
        let folder = std::path::PathBuf::from(folder);
        let manifest = cyrus_assets::model_pack::native::Manifest::load(&folder).unwrap();
        let install = cyrus_assets::install::GameInstall::open(&manifest.install).unwrap();
        let world = cyrus_assets::native::geometry::world(&install.root, "ISLAND").unwrap();
        let glb = gltf::Gltf::from_slice(&world.glb).unwrap();
        let buffer = glb.blob.as_deref().unwrap();
        let mut checked = std::collections::BTreeSet::new();
        for primitive in glb.meshes().flat_map(|mesh| mesh.primitives()) {
            let reader = primitive.reader(|_| Some(buffer));
            let positions = reader.read_positions().unwrap().collect::<Vec<_>>();
            let indices = reader
                .read_indices()
                .map(|indices| indices.into_u32().collect())
                .unwrap_or_else(|| (0..positions.len() as u32).collect());
            let source = Geometry {
                positions: positions.clone(),
                indices,
            };
            if source.positions.len() > 60_000
                || source.indices.len() > 15_000
                || !manifest
                    .meshes
                    .contains_key(&source.model_key("barrel").unwrap())
            {
                continue;
            }
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.clone());
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_NORMAL,
                reader.read_normals().unwrap().collect::<Vec<_>>(),
            );
            mesh.insert_indices(bevy::mesh::Indices::U32(source.indices.clone()));
            let extras = primitive.extras().as_ref().unwrap().get();
            let (prepared, _, _) =
                crate::lighting::model_mesh_at(&mesh, extras, None, false).unwrap();
            assert_eq!(
                geometry(&prepared).unwrap().key().unwrap(),
                source.key().unwrap()
            );
            let refined = manifest.read(&folder, &source, "barrel").unwrap().unwrap();
            if refined.hidden {
                assert!(refined.surface.is_none());
                continue;
            }
            assert!(
                refined.surface.is_some(),
                "real remodels must replace material UVs and atlas"
            );
            let (generated, extras) = replacement(&prepared, extras, &refined).unwrap();
            assert_eq!(generated.count_vertices(), refined.vertices.len());
            assert_ne!(geometry(&generated).unwrap().positions, positions);
            assert_eq!(
                generated.attribute(Mesh::ATTRIBUTE_UV_0),
                Some(&VertexAttributeValues::Float32x2(
                    refined.surface.as_ref().unwrap().uv.clone()
                ))
            );
            let extras: serde_json::Value = serde_json::from_str(&extras).unwrap();
            assert!(
                extras.get("rgpre_texcoords").is_none(),
                "normalized upstream UVs must not be interpreted as original pixel coordinates"
            );
            assert_eq!(
                extras["rgpre_admission"]["polygons"]
                    .as_array()
                    .unwrap()
                    .len(),
                generated.count_vertices() / 3
            );
            checked.insert(source.model_key("barrel").unwrap());
        }
        assert!(
            checked.len() >= 2,
            "completed pack must bind both ISLAND barrel material primitives"
        );
    }
}
