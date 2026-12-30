//! Completed local packs replace only rendered static scenery; selection never changes fidelity.
use anyhow::{Result, ensure};
use bevy::{
    camera::primitives::MeshAabb,
    gltf::GltfExtras,
    mesh::{PrimitiveTopology, VertexAttributeValues},
    prelude::*,
};
pub use cyrus_assets::model_pack::Selection;
use cyrus_assets::model_pack::{Geometry, Refined};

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

    fn load(&self, geometry: &Geometry) -> Result<Option<Refined>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(manifest) = &self.manifest {
            return manifest.read(&self.folder, geometry);
        }
        let _ = geometry;
        Ok(None)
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
    app.insert_resource(pack)
        .add_systems(Update, apply.after(crate::fog::SceneModelsReady));
}

#[derive(Component)]
pub(crate) struct Replacement {
    original: Handle<Mesh>,
    original_extras: String,
    generated: Handle<Mesh>,
    generated_extras: String,
    selected: Selection,
    vertices: usize,
}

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
    if let Some(pixels) = extras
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

#[allow(
    clippy::type_complexity,
    reason = "The primitive query keeps render-only eligibility and reversible state together"
)]
pub(crate) fn apply(
    mut commands: Commands,
    mut pack: ResMut<ModelPack>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut primitives: Query<
        (
            Entity,
            &mut Mesh3d,
            &mut GltfExtras,
            Option<&mut Replacement>,
        ),
        (With<crate::fog::PreparedModel>, Without<Unchanged>),
    >,
    names: Query<&Name>,
    parents: Query<&ChildOf>,
    staged: Query<(), With<crate::persistence::StagedRenderRoot>>,
) {
    if pack.selected == Selection::Original && !pack.is_changed() {
        return;
    }
    let mut remaining = 1_000_000_usize.saturating_sub(
        primitives
            .iter()
            .filter_map(|(_, _, _, replacement)| replacement)
            .map(|replacement| replacement.vertices)
            .sum(),
    );
    let mut processed = 0;
    for (entity, mut handle, mut extras, current) in &mut primitives {
        if std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .any(|ancestor| staged.contains(ancestor))
        {
            continue;
        }
        if let Some(mut current) = current {
            if current.selected != pack.selected {
                let (mesh, value) = match pack.selected {
                    Selection::Original => (&current.original, &current.original_extras),
                    Selection::Reworked => (&current.generated, &current.generated_extras),
                };
                handle.0 = mesh.clone();
                extras.value.clone_from(value);
                if let Some(bounds) = meshes.get(&handle.0).and_then(Mesh::get_aabb) {
                    commands.entity(entity).insert(bounds);
                }
                current.selected = pack.selected;
            }
            continue;
        }
        if pack.selected != Selection::Reworked {
            continue;
        }
        let static_model = std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .filter_map(|ancestor| names.get(ancestor).ok())
            .any(|name| {
                name.as_str().split_once('_').is_some_and(|(index, _)| {
                    index.strip_prefix('S').is_some_and(|digits| {
                        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                    })
                })
            });
        if !static_model {
            commands.entity(entity).insert(Unchanged);
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&extras.value) else {
            continue;
        };
        if value.get("rgpre_geometry").is_some() {
            commands.entity(entity).insert(Unchanged);
            continue;
        }
        let Some(original) = meshes.get(&handle.0) else {
            continue;
        };
        if processed >= 32 {
            break;
        }
        processed += 1;
        let result = (|| -> Result<Option<(Mesh, String)>> {
            let geometry = geometry(original)?;
            if geometry.positions.len() > 60_000 || geometry.indices.len() > 15_000 {
                return Ok(None);
            }
            pack.load(&geometry)?
                .map(|refined| replacement(original, &extras.value, &refined))
                .transpose()
        })();
        match result {
            Ok(Some((mesh, value))) => {
                let vertices = mesh.count_vertices();
                if vertices > remaining {
                    commands.entity(entity).insert(Unchanged);
                    pack.problem = Some(
                        "Scene refinement budget reached; remaining scenery uses Original.".into(),
                    );
                    continue;
                }
                remaining -= vertices;
                let generated = meshes.add(mesh);
                commands.entity(entity).insert(Replacement {
                    original: handle.0.clone(),
                    original_extras: extras.value.clone(),
                    generated: generated.clone(),
                    generated_extras: value.clone(),
                    selected: Selection::Reworked,
                    vertices,
                });
                handle.0 = generated;
                extras.value = value;
                if let Some(bounds) = meshes.get(&handle.0).and_then(Mesh::get_aabb) {
                    commands.entity(entity).insert(bounds);
                }
            }
            Ok(None) => {
                commands.entity(entity).insert(Unchanged);
            }
            Err(error) => {
                commands.entity(entity).insert(Unchanged);
                pack.problem = Some(format!(
                    "Static model {entity:?}: {error:#}; using original geometry."
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let refined = source.refine().unwrap().unwrap();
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
        use cyrus_assets::model_pack::native::Manifest;
        let source = source();
        let refined = source.refine().unwrap().unwrap();
        let key = source.key().unwrap();
        let bytes = serde_json::to_vec(&refined).unwrap();
        let folder = std::env::temp_dir().join(format!("cyrus-pack-live-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{key}.json")), &bytes).unwrap();
        let manifest = Manifest {
            version: 1,
            install: Default::default(),
            meshes: [(key, blake3::hash(&bytes).to_hex().to_string())].into(),
        };
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, source.positions);
        mesh.insert_indices(bevy::mesh::Indices::U32(source.indices));
        let mut assets = Assets::default();
        let original = assets.add(mesh);
        let extras = r#"{"rgpre_admission":{"version":1,"radius_fixed":100,"polygons":[]}}"#;
        let mut app = App::new();
        app.insert_resource(assets)
            .init_resource::<cyrus_game::fidelity::Fidelity>()
            .insert_resource(ModelPack {
                available: true,
                manifest: Some(manifest),
                folder: folder.clone(),
                ..Default::default()
            })
            .add_systems(Update, apply);
        let entity = app
            .world_mut()
            .spawn((
                Name::new("S000_TEST"),
                Mesh3d(original.clone()),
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
        app.update();
        let generated = app.world().get::<Mesh3d>(entity).unwrap().0.clone();
        assert_ne!(generated, original);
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
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, original);
        assert_eq!(app.world().get::<GltfExtras>(entity).unwrap().value, extras);
        app.world_mut().resource_mut::<ModelPack>().selected = Selection::Reworked;
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, generated);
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
                || !manifest.meshes.contains_key(&source.key().unwrap())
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
            let refined = manifest.read(&folder, &source).unwrap().unwrap();
            let (generated, extras) = replacement(&prepared, extras, &refined).unwrap();
            assert_eq!(generated.count_vertices(), refined.vertices.len());
            assert_ne!(geometry(&generated).unwrap().positions, positions);
            let extras: serde_json::Value = serde_json::from_str(&extras).unwrap();
            assert_eq!(
                extras["rgpre_admission"]["polygons"]
                    .as_array()
                    .unwrap()
                    .len(),
                generated.count_vertices() / 3
            );
            return;
        }
        panic!("completed pack contains no matching ISLAND static primitive");
    }
}
