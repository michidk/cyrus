//! Separate model draw geometry preserves authored pose/admission topology while clipping lit RGB.
//!
//! Model color setup: <https://github.com/michidk/redguard-preservation/commit/8e504c1>.
//! Model projection: <https://github.com/michidk/redguard-preservation/commit/c91863c>.
//! Model clipping: <https://github.com/michidk/redguard-preservation/commit/dd8c5f8>.
use super::{ModelExtension, SceneMaterial, texture::admission::Model};
use crate::{
    camera::ViewCamera,
    terrain::{ClipVertex, Preparation},
};
use anyhow::ensure;
use bevy::{
    camera::visibility::{NoFrustumCulling, RenderLayers},
    gltf::GltfExtras,
    mesh::{MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
    render::render_resource::VertexFormat,
};
use cyrus_game::fidelity::{Area, Fidelity, Mode};
use std::collections::{HashMap, HashSet};

pub(super) const PROJECTED: MeshVertexAttribute =
    MeshVertexAttribute::new("Model_Projected", 83010, VertexFormat::Float32x4);

#[derive(Component)]
struct Source {
    draw: Entity,
    polygons: Model,
    pixels: Option<Vec<[f32; 2]>>,
    previous: Option<(Mat4, Mat4, Vec2, AssetId<Mesh>, ModelExtension, Vec2)>,
    /// The last preparation attempt stopped before recording `previous` for its inputs, so the
    /// next frame must retry even if no input reports a change.
    pending: bool,
}

impl Source {
    fn discard_draw(&mut self, draw: &mut Mesh3d, meshes: &mut Assets<Mesh>) {
        if let Some(mut target) = meshes.get_mut(&draw.0) {
            *target = Mesh::new(PrimitiveTopology::TriangleList, default());
        }
        self.previous = None;
        self.pending = true;
    }
}

#[derive(Component)]
pub(super) struct Draw;

#[derive(Component)]
struct Inspected;

pub(super) fn register(app: &mut App) {
    app.add_systems(
        Update,
        bind.after(super::apply_scene_fog)
            .after(crate::model_pack::apply),
    )
    .add_systems(
        PostUpdate,
        prepare
            .after(TransformSystems::Propagate)
            .after(bevy::camera::CameraUpdateSystems)
            .after(crate::animation::PoseRender)
            .before(bevy::asset::AssetEventSystems),
    )
    .add_systems(PostUpdate, swap_for_modern_lighting.before(prepare))
    .add_systems(
        PostUpdate,
        sync_draw_transforms
            .after(TransformSystems::Propagate)
            .after(crate::script_transform::apply)
            .before(prepare),
    );
}

/// The render layers a clipped model's draw had before modern lighting took over its drawing.
#[derive(Component)]
struct ModernDrawn(RenderLayers);

pub(crate) fn model_render_layers(world: &World, entity: Entity) -> Option<RenderLayers> {
    if let Some(ModernDrawn(layers)) = world.get::<ModernDrawn>(entity) {
        return Some(layers.clone());
    }
    let drawn = world
        .get::<Source>(entity)
        .map_or(entity, |source| source.draw);
    world.get::<RenderLayers>(drawn).cloned()
}

/// While `Area::Lighting` is Modern, traced or not, a clipped model draws its full
/// world-space source mesh, which can cast shadows, fill the depth prepass and be traced, and its
/// camera-space draw stops drawing.
/// Back in Faithful the draw returns and rebuilds its geometry on the next preparation.
fn swap_for_modern_lighting(
    mut commands: Commands,
    fidelity: Res<Fidelity>,
    mut sources: Query<(Entity, &mut Source, Option<&ModernDrawn>), Without<Draw>>,
    draws: Query<Option<&RenderLayers>, With<Draw>>,
) {
    let modern = fidelity.mode(Area::Lighting) == Mode::Modern;
    for (entity, mut source, drawn) in &mut sources {
        match (modern, drawn) {
            (true, None) => {
                let layers = draws
                    .get(source.draw)
                    .ok()
                    .flatten()
                    .cloned()
                    .unwrap_or_default();
                commands.entity(source.draw).insert(RenderLayers::none());
                commands
                    .entity(entity)
                    .insert((layers.clone(), ModernDrawn(layers)));
            }
            (false, Some(ModernDrawn(layers))) => {
                commands.entity(source.draw).insert(layers.clone());
                commands
                    .entity(entity)
                    .insert(RenderLayers::none())
                    .remove::<ModernDrawn>();
                source.previous = None;
            }
            _ => {}
        }
    }
}

/// A draw child has an identity local transform, so its world transform is its source's. Script pose
/// application writes world transforms directly and ordinary propagation skips clean subtrees, which
/// left restored draws at the origin while their clipping used the source: the GPU world position then
/// disagreed with the projected one and the fog distance clip discarded the geometry.
fn sync_draw_transforms(
    mut draws: Query<(&ChildOf, &mut GlobalTransform), With<Draw>>,
    sources: Query<&GlobalTransform, Without<Draw>>,
) {
    for (parent, mut global) in &mut draws {
        if let Ok(source) = sources.get(parent.parent()) {
            global.set_if_neq(*source);
        }
    }
}

// Binding joins source geometry, metadata and its existing material/layer ownership.
#[allow(clippy::type_complexity)]
fn bind(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    materials: Res<Assets<SceneMaterial>>,
    sources: Query<
        (
            Entity,
            &Mesh3d,
            &MeshMaterial3d<SceneMaterial>,
            &GltfExtras,
            Option<&RenderLayers>,
        ),
        (
            Without<Inspected>,
            Without<Draw>,
            Without<crate::flat::Flat>,
        ),
    >,
) {
    for (entity, mesh, material, extras, layers) in &sources {
        let Some(material_asset) = materials.get(&material.0) else {
            continue;
        };
        if material_asset.extension.lighting.w < 0.0
            || material_asset.extension.lighting.w as u8 & 4 != 0
        {
            continue;
        }
        let Some(mesh) = meshes.get(&mesh.0) else {
            continue;
        };
        let parsed = (|| -> anyhow::Result<(Model, Option<Vec<[f32; 2]>>)> {
            let model = Model::parse(&extras.value)?
                .ok_or_else(|| anyhow::anyhow!("missing authored polygons"))?;
            let Some(VertexAttributeValues::Float32x3(positions)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                anyhow::bail!("missing model positions");
            };
            model.validate(positions)?;
            let pixels = if material_asset.extension.texture_layout.x != 0 {
                Some(crate::sampling::pixel_coordinates(
                    &extras.value,
                    positions.len(),
                )?)
            } else {
                None
            };
            Ok((model, pixels))
        })();
        commands.entity(entity).try_insert(Inspected);
        let (polygons, pixels) = match parsed {
            Ok(model) => model,
            Err(error) => {
                error!(
                    "model {entity:?}: camera clipping unavailable: {error}; re-export the world"
                );
                commands.entity(entity).try_insert(Visibility::Hidden);
                continue;
            }
        };
        let draw_mesh = meshes.add(Mesh::new(PrimitiveTopology::TriangleList, default()));
        let draw = commands
            .spawn((
                Draw,
                Mesh3d(draw_mesh),
                MeshMaterial3d(material.0.clone()),
                Transform::IDENTITY,
                Visibility::Inherited,
                NoFrustumCulling,
                layers.cloned().unwrap_or_default(),
                ChildOf(entity),
            ))
            .id();
        commands.entity(entity).try_insert((
            RenderLayers::none(),
            Source {
                draw,
                polygons,
                pixels,
                previous: None,
                pending: true,
            },
        ));
        // The source can be despawned before these commands apply; its draw entity is then orphaned.
        commands.queue(move |world: &mut World| {
            if world.get_entity(entity).is_err() {
                world.despawn(draw);
            }
        });
    }
}

// Preparation consumes independent camera, mesh, material and image change streams.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(
    mut sources: Query<
        (
            Ref<Mesh3d>,
            Ref<GlobalTransform>,
            Ref<MeshMaterial3d<SceneMaterial>>,
            &mut Source,
            Option<Ref<crate::animation::BoundFrameMesh>>,
            Ref<GltfExtras>,
            Has<crate::pose_override::FrozenPrimitive>,
        ),
        Without<Draw>,
    >,
    mut draws: Query<(&mut Mesh3d, &mut MeshMaterial3d<SceneMaterial>), With<Draw>>,
    cameras: Query<(&GlobalTransform, &Projection, &Camera), With<ViewCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    materials: Res<Assets<SceneMaterial>>,
    images: Res<Assets<Image>>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    mut image_events: MessageReader<AssetEvent<Image>>,
    material_events: Option<MessageReader<AssetEvent<SceneMaterial>>>,
    mut clip: Local<Preparation>,
    mut previous_view: Local<Option<(Mat4, Vec2, Vec2)>>,
    mut light_tables: Local<HashMap<AssetId<Image>, Option<Vec<u8>>>>,
    fidelity: Res<Fidelity>,
) {
    let changed_meshes: HashSet<_> = mesh_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } | AssetEvent::Added { id } => Some(*id),
            _ => None,
        })
        .collect();
    let changed_images: HashSet<_> = image_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } | AssetEvent::Added { id } => Some(*id),
            _ => None,
        })
        .collect();
    // Without the stream nothing reports material changes, so every source is re-checked.
    let changed_materials: Option<HashSet<_>> = material_events.map(|mut events| {
        events
            .read()
            .filter_map(|event| match event {
                AssetEvent::Modified { id } | AssetEvent::Added { id } => Some(*id),
                _ => None,
            })
            .collect()
    });
    // Modern lighting and ray tracing draw the sources themselves; see `swap_for_modern_lighting`.
    // Changes made meanwhile are not tracked, so the first faithful view afterwards re-checks every
    // source.
    if fidelity.mode(Area::Lighting) == Mode::Modern {
        *previous_view = None;
        return;
    }
    let Ok((camera, projection, viewport_camera)) = cameras.single() else {
        return;
    };
    let Some(viewport) = viewport_camera.physical_viewport_size() else {
        return;
    };
    if viewport.min_element() == 0 {
        return;
    }
    let viewport = viewport.as_vec2();
    let camera = camera.to_matrix();
    let projection = projection.get_clip_from_view();
    let scale = Vec2::new(projection.x_axis.x, projection.y_axis.y);
    // Every input of a source's key is either this view or reports its own change, so a source
    // whose inputs are all unchanged keeps the draw it prepared last.
    let view_unchanged =
        previous_view.replace((camera, scale, viewport)) == Some((camera, scale, viewport));
    // Asset events publish after preparation, so in-place edits made this frame are found by
    // value: material extensions are part of each source's key, and light tables are compared
    // here. In-place source mesh edits mark their entity (animation pose, `Mesh3d`) and are
    // otherwise caught by the next frame's events; a store-wide mesh tick would re-clip every
    // model whenever water or any animation writes a mesh.
    let mut edited_lights = HashSet::new();
    if images.is_changed() {
        light_tables.retain(|id, bytes| match images.get(*id) {
            Some(image) if image.data == *bytes => true,
            Some(image) => {
                bytes.clone_from(&image.data);
                edited_lights.insert(*id);
                true
            }
            None => {
                edited_lights.insert(*id);
                false
            }
        });
    }
    for (mesh, transform, material, mut source, animated, extras, owned) in &mut sources {
        if extras.is_changed() {
            let refreshed = (|| -> anyhow::Result<_> {
                let model = Model::parse(&extras.value)?
                    .ok_or_else(|| anyhow::anyhow!("missing asset-pack polygons"))?;
                let Some(VertexAttributeValues::Float32x3(positions)) = meshes
                    .get(&mesh.0)
                    .and_then(|mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION))
                else {
                    anyhow::bail!("missing asset-pack positions")
                };
                model.validate(positions)?;
                let uses_pixels = materials
                    .get(&material.0)
                    .is_some_and(|asset| asset.extension.texture_layout.x != 0);
                let pixels = uses_pixels
                    .then(|| crate::sampling::pixel_coordinates(&extras.value, positions.len()))
                    .transpose()?;
                Ok((model, pixels))
            })();
            match refreshed {
                Ok((polygons, pixels)) => {
                    source.polygons = polygons;
                    source.pixels = pixels;
                    source.pending = true;
                }
                Err(error) => {
                    error!("asset-pack clipping: {error:#}");
                    source.pending = true;
                    continue;
                }
            }
        }
        if view_unchanged
            && !source.pending
            && !source.is_added()
            && !mesh.is_changed()
            && meshes.contains(&mesh.0)
            && !transform.is_changed()
            && !material.is_changed()
            && source.previous.as_ref().is_some_and(|previous| {
                !edited_lights.contains(&previous.4.lights.id())
                    && materials
                        .get(&material.0)
                        .is_some_and(|asset| asset.extension == previous.4)
            })
            && !animated.as_ref().is_some_and(|pose| pose.is_changed())
            && !changed_meshes.contains(&mesh.0.id())
            && changed_materials
                .as_ref()
                .is_some_and(|changed| !changed.contains(&material.0.id()))
            && (changed_images.is_empty()
                || source
                    .previous
                    .as_ref()
                    .is_some_and(|previous| !changed_images.contains(&previous.4.lights.id())))
            && draws
                .get(source.draw)
                .is_ok_and(|(draw, _)| meshes.contains(&draw.0))
        {
            continue;
        }
        source.pending = true;
        let Ok((mut draw, mut draw_material)) = draws.get_mut(source.draw) else {
            continue;
        };
        let Some(material_asset) = materials.get(&material.0) else {
            source.discard_draw(&mut draw, &mut meshes);
            continue;
        };
        let extension = &material_asset.extension;
        let key = (
            camera,
            transform.to_matrix(),
            scale,
            mesh.0.id(),
            extension.clone(),
            viewport,
        );
        if draw_material.0 != material.0 {
            draw_material.0 = material.0.clone();
        }
        if source.previous.as_ref() == Some(&key)
            && meshes.contains(&draw.0)
            && meshes.contains(&mesh.0)
            && !mesh.is_changed()
            && !animated.as_ref().is_some_and(|pose| pose.is_changed())
            && !changed_meshes.contains(&mesh.0.id())
            && !changed_images.contains(&extension.lights.id())
            && !edited_lights.contains(&extension.lights.id())
        {
            source.pending = false;
            continue;
        }
        let (Some(original), Some(lights)) = (meshes.get(&mesh.0), images.get(&extension.lights))
        else {
            source.discard_draw(&mut draw, &mut meshes);
            continue;
        };
        light_tables
            .entry(extension.lights.id())
            .or_insert_with(|| lights.data.clone());
        let result = draw_mesh(
            original,
            &source.polygons,
            source.pixels.as_deref(),
            key.1,
            camera,
            scale,
            viewport.to_array(),
            extension,
            lights,
            animated.is_some()
                || (owned
                    && original
                        .attribute(crate::animation::ATTRIBUTE_FACE_NORMAL)
                        .is_some()),
            &mut clip,
        );
        match result {
            Ok(prepared) => {
                if let Some(mut target) = meshes.get_mut(&draw.0) {
                    *target = prepared;
                } else {
                    draw.0 = meshes.add(prepared);
                }
                // Bevy re-reads a mesh's place in its vertex buffers only for entities whose `Mesh3d` or
                // bounds changed; this draw has no bounds, so a rewritten mesh that moved would
                // otherwise be drawn from its old place, with other meshes' vertices.
                draw.set_changed();
                source.previous = Some(key);
                source.pending = false;
            }
            Err(error) => {
                error!("model {:?}: camera clipping failed: {error}", mesh.0.id());
                if let Some(mut target) = meshes.get_mut(&draw.0) {
                    *target = Mesh::new(PrimitiveTopology::TriangleList, default());
                    draw.set_changed();
                } else {
                    draw.0 = meshes.add(Mesh::new(PrimitiveTopology::TriangleList, default()));
                }
                source.previous = Some(key);
                source.pending = false;
            }
        }
    }
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    (a.x * b.x + a.y * b.y) + a.z * b.z
}

/// Runtime light records use the same ordered list and quantized distance as the shader.
fn light_colors(
    mesh: &Mesh,
    transform: Mat4,
    material: &ModelExtension,
    lights: &Image,
) -> anyhow::Result<Vec<[f32; 4]>> {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        anyhow::bail!("missing positions")
    };
    let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
    else {
        anyhow::bail!("missing normals")
    };
    let Some(VertexAttributeValues::Float32x2(inputs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1)
    else {
        anyhow::bail!("missing lighting inputs")
    };
    ensure!(
        normals.len() == positions.len() && inputs.len() == positions.len(),
        "lighting input count mismatch"
    );
    let retained = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(VertexAttributeValues::Float32x4(colors)) => {
            ensure!(
                colors.len() == positions.len(),
                "retained color count mismatch"
            );
            Some(colors)
        }
        _ => None,
    };
    let axes = Vec3::new(-1.0, -1.0, 1.0);
    let (origin, basis) = if material.lighting.y != 0.0 {
        (
            material.placement.w_axis.truncate(),
            Mat3::from_mat4(material.placement),
        )
    } else {
        (
            transform.w_axis.truncate() * axes * 20.0 + Vec3::new(0.0, 0.0, 65_535.996),
            Mat3::from_cols(
                transform.x_axis.truncate() * axes * axes.x,
                transform.y_axis.truncate() * axes * axes.y,
                transform.z_axis.truncate() * axes * axes.z,
            ),
        )
    };
    let mut selected = Vec::new();
    if let Some(data) = &lights.data {
        for record in data.as_chunks::<32>().0.iter().skip(256) {
            let (words, _) = record.as_chunks::<4>();
            let values: [f32; 8] = std::array::from_fn(|i| f32::from_le_bytes(words[i]));
            let relative = Vec3::new(values[0], values[1], values[2]) - origin;
            if dot(relative, relative) - material.lighting.x * material.lighting.x
                <= values[3] * values[3]
            {
                selected.push((
                    basis.transpose() * relative,
                    Vec3::new(values[4], values[5], values[6]),
                    values[7],
                ));
            }
        }
    }
    Ok(positions
        .iter()
        .zip(normals)
        .zip(inputs)
        .enumerate()
        .map(|(i, ((position, normal), input))| {
            let position = Vec3::from(*position);
            let normal = Vec3::from(*normal);
            let mut color = retained.map_or_else(
                || {
                    let weight = (-dot(
                        material.fog.direction.truncate(),
                        transform.transform_vector3(normal),
                    ))
                    .max(0.0);
                    material.fog.ambient.truncate()
                        + Vec3::splat(input[0])
                        + material.fog.directional.truncate() * weight
                },
                |colors| Vec3::from_slice(&colors[i]) * 255.0,
            );
            for &(light, strength, numerator) in &selected {
                let delta = position * axes * 20.0 - light;
                let squared = dot(delta, delta);
                if squared == 0.0 {
                    continue;
                }
                let (distance, inverse) = crate::lighting::quantized_distance(squared);
                let normal_dot = dot(delta * inverse, normal * axes);
                if normal_dot >= 0.0 {
                    continue;
                }
                let attenuation = numerator / ((2.0 * distance + squared) + distance);
                if attenuation >= 0.0 {
                    color += strength * (-normal_dot * attenuation);
                }
            }
            let solid = retained.is_none() && material.solid_color.w != 0.0;
            let tint = if solid {
                material.solid_color.truncate() / 256.0
            } else {
                Vec3::splat(if retained.is_some() { 1.0 } else { input[1] })
            };
            let rgb = color.clamp(Vec3::ZERO, Vec3::splat(255.0)) * tint;
            [
                rgb.x,
                rgb.y,
                rgb.z,
                retained.map_or(f32::from(u8::from(solid)), |colors| colors[i][3]),
            ]
        })
        .collect())
}

// Each input is a separate documented stage: topology, pose, view, lighting and clipping.
#[allow(clippy::too_many_arguments)]
fn draw_mesh(
    original: &Mesh,
    model: &Model,
    pixels: Option<&[[f32; 2]]>,
    transform: Mat4,
    camera: Mat4,
    scale: Vec2,
    viewport: [f32; 2],
    material: &ModelExtension,
    lights: &Image,
    animated: bool,
    clip: &mut Preparation,
) -> anyhow::Result<Mesh> {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        original.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        anyhow::bail!("missing positions")
    };
    let Some(VertexAttributeValues::Float32x3(normals)) =
        original.attribute(Mesh::ATTRIBUTE_NORMAL)
    else {
        anyhow::bail!("missing normals")
    };
    let Some(VertexAttributeValues::Float32x2(uv)) = original.attribute(Mesh::ATTRIBUTE_UV_0)
    else {
        anyhow::bail!("missing texture coordinates")
    };
    model.validate(positions)?;
    ensure!(
        normals.len() == positions.len() && uv.len() == positions.len(),
        "vertex attribute count mismatch"
    );
    ensure!(
        pixels.is_none_or(|p| p.len() == positions.len()),
        "original texture coordinate count mismatch"
    );
    let face_normals = if animated {
        let Some(VertexAttributeValues::Float32x3(values)) =
            original.attribute(crate::animation::ATTRIBUTE_FACE_NORMAL)
        else {
            anyhow::bail!("missing animated face normals")
        };
        ensure!(
            values.len() == positions.len(),
            "face normal count mismatch"
        );
        Some(values)
    } else {
        None
    };
    let camera_from_local = crate::camera::model_view_transform(camera, transform);
    let center = camera_from_local.transform_point3(Vec3::ZERO) * 20.0;
    if super::texture::admission::classify(
        [center.x * scale.x, -center.y * scale.y, -center.z],
        model.radius_fixed as f32 / 256.0,
        scale,
        [material.fog.clipping.x, material.fog.clipping.y],
    )
    .is_none()
    {
        return Ok(prepared_mesh(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Default::default(),
            Default::default(),
        ));
    }
    let colors = light_colors(original, transform, material, lights)?;
    let local_camera = crate::camera::model_view_transform(transform, camera)
        .w_axis
        .truncate();
    let mut output_positions = Vec::new();
    let mut output_normals = Vec::new();
    let mut output_uv = Vec::new();
    let mut output_colors = Vec::new();
    let mut projected = Vec::new();
    let mut color_planes: [Vec<[i32; 4]>; 3] = Default::default();
    let mut texture_planes: [Vec<[u32; 4]>; 5] = Default::default();
    for polygon in &model.polygons {
        let indices = polygon
            .vertices
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing polygon corners"))?;
        let first = indices[0];
        let normal = if let Some(face_normals) = face_normals {
            face_normals[first]
        } else {
            polygon
                .normal
                .ok_or_else(|| anyhow::anyhow!("missing polygon normal"))?
        };
        if dot(
            Vec3::from(positions[first]) - local_camera,
            Vec3::from(normal),
        ) >= 0.0
        {
            continue;
        }
        let admitted = clip.admits(
            indices.iter().map(|&i| {
                let point = camera_from_local.transform_point3(Vec3::from(positions[i])) * 20.0;
                ClipVertex {
                    camera: [point.x * scale.x, -point.y * scale.y, -point.z],
                    local: positions[i],
                    normal: normals[i],
                    uv: pixels.map_or(uv[i], |p| {
                        [
                            p[i][0] * material.texture_scale.x,
                            p[i][1] * material.texture_scale.y,
                        ]
                    }),
                    rgb: [colors[i][0], colors[i][1], colors[i][2]],
                    ..default()
                }
            }),
            [material.fog.clipping.x, material.fog.clipping.y],
        );
        if !admitted {
            continue;
        }
        let corners = clip.polygon();
        for i in 1..corners.len() - 1 {
            let vertices = [corners[0], corners[i], corners[i + 1]]
                .map(|v| crate::terrain::project(v, viewport));
            let Some(triangle) = crate::terrain::prepare_triangle(vertices) else {
                continue;
            };
            let mut words = [0; 20];
            for (value, pair) in triangle
                .texture
                .into_iter()
                .flatten()
                .zip(words.as_chunks_mut::<2>().0)
            {
                pair.copy_from_slice(&[value as u32, (value >> 32) as u32]);
            }
            for vertex in triangle.vertices {
                for (values, chunk) in texture_planes.iter_mut().zip(words.as_chunks::<4>().0) {
                    values.push(*chunk);
                }
                let v = vertex.vertex;
                let screen = vertex.screen;
                for (channel, values) in color_planes.iter_mut().enumerate() {
                    let [start, dx, dy] = triangle.planes[channel];
                    let anchor = triangle.anchor.get(channel).copied().unwrap_or(0);
                    values.push([start, dx, dy, anchor]);
                }
                projected.push([screen[0], screen[1], v.camera[2] / 20.0, 0.0]);
                output_positions.push(v.local);
                output_normals.push(v.normal);
                output_uv.push(v.uv);
                output_colors.push([
                    v.rgb[0] / 255.0,
                    v.rgb[1] / 255.0,
                    v.rgb[2] / 255.0,
                    colors[first][3],
                ]);
            }
        }
    }
    Ok(prepared_mesh(
        output_positions,
        output_normals,
        output_uv,
        output_colors,
        projected,
        color_planes,
        texture_planes,
    ))
}

fn prepared_mesh(
    output_positions: Vec<[f32; 3]>,
    output_normals: Vec<[f32; 3]>,
    output_uv: Vec<[f32; 2]>,
    output_colors: Vec<[f32; 4]>,
    projected: Vec<[f32; 4]>,
    color_planes: [Vec<[i32; 4]>; 3],
    texture_planes: [Vec<[u32; 4]>; 5],
) -> Mesh {
    let count = output_positions.len();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, output_positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, output_normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, output_uv);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[-1.0, 1.0]; count]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, output_colors);
    mesh.insert_attribute(PROJECTED, projected);
    for (attribute, values) in [
        crate::terrain::RED,
        crate::terrain::GREEN,
        crate::terrain::BLUE,
    ]
    .into_iter()
    .zip(color_planes)
    {
        mesh.insert_attribute(attribute, values);
    }
    for (attribute, values) in crate::terrain::TEXTURE.into_iter().zip(texture_planes) {
        mesh.insert_attribute(attribute, values);
    }
    mesh
}

#[cfg(test)]
mod tests;
