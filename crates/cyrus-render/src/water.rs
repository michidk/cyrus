//! Private terrain meshes, shading normals and wave playback from preservation.
mod checkpoint;
mod heights;
mod preparation;
pub use checkpoint::{TerrainCandidate, TerrainMeshReplacement, TerrainPlaybackSnapshot};
pub use heights::CameraTerrainView;
pub use preparation::{PreparedTerrainMesh, TerrainTarget};

use crate::environment::EnvironmentRequest;
use bevy::camera::primitives::MeshAabb;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use cyrus_assets::environment::Environment;
use cyrus_assets::environment::Water;
use cyrus_game::fidelity::Area;
use cyrus_game::fidelity::Fidelity;
use cyrus_game::fidelity::Mode;
use cyrus_world::heading::wrap;

// Preservation's exporter uses 20 engine units per unit and 256 per grid cell.
pub(crate) const CELL_SIZE: f32 = 256.0 / 20.0;
const BIOS_TICKS_PER_SECOND: f64 = 1_193_182.0 / 65_536.0;

struct TerrainMesh {
    entity: Entity,
    original: Handle<Mesh>,
    animated: Handle<Mesh>,
    vertices: Vec<usize>,
    source: crate::terrain::Source,
    view: Option<crate::terrain::View>,
}

/// Private terrain instances and history retained between presentation updates.
/// Replacement APIs require independently prepared scene and environment inputs.
#[derive(Resource, Default)]
pub struct WaterPlayback {
    source: Option<AssetId<Environment>>,
    base: Vec<[f32; 3]>,
    /// Where the terrain meets the water, for the terrain.s water channel.
    shore: preparation::Shore,
    terrain: Vec<TerrainMesh>,
    tick: Option<u64>,
    window: Option<crate::terrain::Window>,
    surface: Surface,
    grid: Vec<[f32; 3]>,
    engine_heights: Vec<f32>,
    normals: Vec<[f32; 3]>,
    dirty_normals: Vec<bool>,
    rgb: Vec<[f32; 3]>,
    camera: CameraGrid,
}

/// `grid` in camera clip units for the view it was transformed with. Kept across frames and
/// updated per changed vertex, so an unchanged view never transforms the whole grid again.
#[derive(Default)]
struct CameraGrid {
    view: Option<(Mat4, Vec2)>,
    positions: Vec<[f32; 3]>,
}

fn camera_point(camera_from_local: Mat4, scale: Vec2, position: [f32; 3]) -> [f32; 3] {
    let p = camera_from_local.transform_point3(Vec3::from(position)) * 20.0;
    [p.x * scale.x, p.y * scale.y, -p.z]
}

impl WaterPlayback {
    /// Whether this owner is bound to the environment asset adopted at publication.
    pub fn is_bound_to(&self, environment: AssetId<Environment>) -> bool {
        self.source == Some(environment)
    }

    /// Rebuild from original meshes after console edits, including bounds and zero-amplitude changes.
    pub(crate) fn invalidate(&mut self) {
        self.source = None;
    }
}

/// Nonzero admission from preservation's water dirty-normal rules, in raw WLD rows.
fn dirty_normals(water: &Water, window: crate::terrain::Window) -> Vec<bool> {
    let mut dirty = vec![false; water.animated_vertices.len()];
    for (vertex, &animated) in water.animated_vertices.iter().enumerate() {
        if !animated || !window.contains(vertex) {
            continue;
        }
        let x = vertex % water.side;
        let row = vertex / water.side;
        for (dx, dr) in [(0, 0), (-1, 0), (-1, -1), (0, -1), (1, 0), (0, 1)] {
            if let Some(x) = x.checked_add_signed(dx)
                && let Some(row) = row.checked_add_signed(dr)
                && x < water.side
                && row < water.side
            {
                dirty[row * water.side + x] = true;
            }
        }
    }
    dirty
}

/// Wave height in engine units, rounded only after the complete expression.
/// `vertex` must be within the validated square grid; timing uses BIOS ticks.
/// Phase starts at the application's clock origin; scene changes do not reset it.
fn wave_height(water: &Water, vertex: usize, ticks: u64, base: f32) -> f32 {
    let x = (vertex % water.side) as i64 - (water.side / 2) as i64;
    let row = (vertex / water.side) as i64 - (water.side / 2) as i64;
    let [amplitude, speed, frequency] = water.parameters;
    let spatial = (x * x + row * row) * frequency as i64;
    let phase = wrap((spatial as u64).wrapping_add(ticks.wrapping_mul((speed as i64) as u64)));
    let sample = cyrus_world::transform::rotation_sample((phase + 512) as usize);
    let bias = amplitude * 0.5;
    (f64::from(sample) * f64::from(amplitude) + f64::from(base) - f64::from(bias)) as f32
}

#[cfg(test)]
fn displacement(water: &Water, vertex: usize, ticks: u64) -> f32 {
    -wave_height(water, vertex, ticks, 0.0) / 20.0
}

/// What moves the water surface this frame.
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Surface {
    /// The original's table wave, on the CPU.
    #[default]
    Original,
    /// The terrain shader moves it, so the mesh keeps the base grid (see `hooks::EffectSlots`).
    Shader,
}

/// The provider hooks water publishes to and reads from.
type Hooks<'w> = (
    Option<ResMut<'w, crate::hooks::WorldFacts>>,
    Option<Res<'w, crate::hooks::EffectSlots>>,
);

/// Publishes the clock, the Lighting mode and the water's wave parameters for a provider.
fn publish_facts(
    facts: &mut crate::hooks::WorldFacts,
    water: Option<&Water>,
    (seconds, modern_lighting): (f32, bool),
) {
    facts.seconds = seconds;
    facts.modern_lighting = modern_lighting;
    facts.water = water.map(|water| {
        let [amplitude, speed, frequency] = water.parameters;
        crate::hooks::WaterFacts {
            amplitude,
            speed,
            frequency,
            cell: CELL_SIZE,
        }
    });
}

/// The loaded world's player scene, whose terrain receives the live vertex heights.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct PlayerTerrain<'w> {
    request: Option<Res<'w, cyrus_script::player::data::PlayerSceneRequest>>,
    scenes: Option<Res<'w, Assets<cyrus_script::player::data::PlayerScene>>>,
}

/// The engine heights the ground queries read: the original's waves on the window's animated
/// vertices and the base heights elsewhere.
fn engine_heights(
    water: Option<&Water>,
    window: crate::terrain::Window,
    ticks: u64,
    base: &[f32],
) -> Vec<f32> {
    base.iter()
        .enumerate()
        .map(|(vertex, &base)| match water {
            Some(water) if water.animated_vertices[vertex] && window.faithful_contains(vertex) => {
                wave_height(water, vertex, ticks, base)
            }
            _ => base,
        })
        .collect()
}

/// Hands the engine heights to the player scene's terrain; ground queries near the camera read
/// these live vertex heights (water moves actors).
fn publish_heights(player: &PlayerTerrain, window: crate::terrain::Window, heights: &[f32]) {
    if heights.len() == 256 * 256
        && let (Some(request), Some(scenes)) = (&player.request, &player.scenes)
        && let Some(terrain) = scenes
            .get(&request.0)
            .and_then(|scene| scene.terrain.as_ref())
    {
        terrain.live().publish(window.engine_center(), heights);
    }
}

/// What `animate_water` reads about a terrain's place in the scene: its parents, whether it is
/// staged, its render layers and its glTF material names.
type WaterHierarchy<'w, 's> = (
    Query<'w, 's, &'static ChildOf>,
    Query<'w, 's, (), With<crate::persistence::StagedRenderRoot>>,
    Query<'w, 's, &'static RenderLayers>,
    Query<'w, 's, &'static bevy::gltf::GltfMaterialName>,
);

// Rendering assets, scene hierarchy, and clock are independent Bevy resources.
#[allow(clippy::too_many_arguments)]
pub(crate) fn animate_water(
    mut commands: Commands,
    request: Res<EnvironmentRequest>,
    environments: Res<Assets<Environment>>,
    time: Res<Time<Real>>,
    clock: Option<Res<crate::presentation_clock::PresentationClock>>,
    fidelity: Res<Fidelity>,
    mut playback: ResMut<WaterPlayback>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut entities: Query<(Entity, &mut Mesh3d)>,
    names: Query<&Name>,
    hierarchy: WaterHierarchy,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::camera::ViewCamera>>,
    transforms: Query<&GlobalTransform>,
    (distance, (mut facts, inputs)): (Option<Res<crate::fog::RenderDistance>>, Hooks),
    (mut preparation, player_scene): (Local<crate::terrain::Preparation>, PlayerTerrain),
) {
    let (parents, staged, layers, material_names) = hierarchy;
    if playback.source != Some(request.0.id())
        || playback
            .terrain
            .iter()
            .any(|terrain| entities.get(terrain.entity).is_err())
    {
        restore_source_meshes(&playback, &mut entities, &mut commands, &meshes);
        *playback = WaterPlayback::default();
    }
    let Some(environment) = environments.get(&request.0) else {
        return;
    };
    let lighting = environment.terrain_lighting.as_ref();
    let water = environment
        .water
        .as_ref()
        .filter(|w| w.parameters[0] != 0.0);
    let Some(heights) = environment.terrain_heights.as_ref() else {
        return;
    };
    let side = heights.side;
    if playback.terrain.is_empty() {
        let terrain: Vec<_> = entities
            .iter()
            .filter(|(entity, _)| {
                !std::iter::once(*entity)
                    .chain(parents.iter_ancestors(*entity))
                    .any(|node| staged.contains(node))
                    && crate::fog::is_under_terrain(*entity, &parents, &names)
            })
            .map(|(entity, mesh)| preparation::TerrainTarget {
                entity,
                mesh: mesh.0.clone(),
                water_texture: crate::fog::is_water_texture(
                    material_names.get(entity).ok(),
                    environment,
                ),
            })
            .collect();
        if terrain.is_empty()
            || terrain
                .iter()
                .any(|target| meshes.get(&target.mesh).is_none())
        {
            return;
        }
        let (prepared, bindings) =
            match WaterPlayback::prepare_meshes(environment, request.0.id(), &terrain, &mut meshes)
            {
                Ok(prepared) => prepared,
                Err(error) => {
                    error_once!("terrain preparation: {error:#}");
                    return;
                }
            };
        for binding in bindings {
            let Ok((_, mut mesh)) = entities.get_mut(binding.entity) else {
                continue;
            };
            mesh.0 = binding.mesh;
            commands
                .entity(binding.entity)
                .insert(crate::animation::PrivateMesh);
            if let Some(bounds) = binding.bounds {
                commands.entity(binding.entity).insert(bounds);
            }
        }
        *playback = prepared;
    }
    let window = cameras.single().ok().and_then(|(view, camera)| {
        let terrain = transforms.get(playback.terrain[0].entity).ok()?;
        let camera_local = terrain
            .affine()
            .inverse()
            .transform_point3(camera.translation());
        let window = crate::terrain::Window::new(camera_local, side);
        Some(if fidelity.mode(Area::Fog) == Mode::Modern {
            let far = distance
                .as_ref()
                .and_then(|d| d.effective(&fidelity))
                .unwrap_or(environment.clipping)[1];
            let projection = view.clip_from_view();
            window.with_far(far, Vec2::new(projection.x_axis.x, projection.y_axis.y))
        } else {
            window
        })
    });
    // Camera removal restores the unprojected mesh using its last admission window.
    let Some(window) = window.or(playback.window) else {
        return;
    };
    let rebuild = playback.window != Some(window);
    if rebuild {
        playback.window = Some(window);
        playback.dirty_normals = water.map_or_else(Vec::new, |w| dirty_normals(w, window));
    }
    let elapsed = crate::presentation_clock::PresentationClock::elapsed(clock.as_deref(), &time);
    let ticks = (elapsed.as_secs_f64() * BIOS_TICKS_PER_SECOND).floor() as u64;
    if let Some(facts) = facts.as_deref_mut() {
        publish_facts(
            facts,
            water,
            (
                elapsed.as_secs_f32(),
                fidelity.mode(Area::Lighting) == Mode::Modern,
            ),
        );
    }
    // Under modern lighting the terrain draws its unprojected mesh, so the terrain shader can move
    // the modern waves; rewriting and uploading the whole terrain mesh every frame cost most of
    // a frame. The mesh then keeps the base grid and only the ground heights follow the waves.
    let shader_waves = water.is_some()
        && inputs
            .as_deref()
            .is_some_and(|inputs| inputs.shader_waves());
    let surface = if shader_waves {
        Surface::Shader
    } else {
        Surface::Original
    };
    let update_grid = if shader_waves {
        playback.tick.is_none() || playback.surface != surface
    } else {
        rebuild
            || playback.tick.is_none()
            || (water.is_some()
                && (surface != Surface::Original
                    || playback.surface != surface
                    || playback.tick != Some(ticks)))
    };
    if let Some(water) = water.filter(|_| shader_waves && !update_grid)
        && (rebuild || playback.tick != Some(ticks))
    {
        playback.tick = Some(ticks);
        playback.engine_heights = engine_heights(Some(water), window, ticks, &heights.heights);
        publish_heights(&player_scene, window, &playback.engine_heights);
    }
    // A faithful wave tick inside an unchanged window moves only the window's animated vertices;
    // everything else keeps the values the last complete update gave it.
    let count = heights.heights.len();
    let wave_tick = update_grid
        && !rebuild
        && playback.tick.is_some()
        && surface == Surface::Original
        && playback.surface == surface
        && [
            playback.grid.len(),
            playback.engine_heights.len(),
            playback.normals.len(),
            playback.dirty_normals.len(),
            playback.rgb.len(),
        ]
        .iter()
        .all(|&len| len == count);
    if let Some(water) = water.filter(|_| wave_tick) {
        advance_wave_tick(
            &mut playback,
            water,
            window,
            ticks,
            heights,
            lighting,
            &player_scene,
        );
    } else if update_grid {
        rebuild_grid(
            &mut playback,
            water,
            surface,
            window,
            ticks,
            heights,
            lighting,
            rebuild,
            &player_scene,
        );
    }
    // Modern lighting draws the whole unprojected terrain, which can cast shadows and
    // be traced, instead of the original's per-frame camera-space preparation.
    let prepare_for_camera = fidelity.mode(Area::Lighting) != Mode::Modern;
    let view = cameras
        .single()
        .ok()
        .filter(|_| prepare_for_camera)
        .and_then(|(camera, transform)| {
            let viewport = camera.physical_viewport_size()?.as_vec2();
            let projection = camera.clip_from_view();
            Some(crate::terrain::View {
                camera_from_local: transform.to_matrix().inverse(),
                scale: Vec2::new(projection.x_axis.x, -projection.y_axis.y),
                viewport: viewport.to_array(),
                clipping: distance
                    .as_ref()
                    .and_then(|d| d.effective(&fidelity))
                    .unwrap_or(environment.clipping),
            })
        });
    let WaterPlayback {
        terrain,
        grid,
        normals,
        rgb,
        camera: camera_grid,
        ..
    } = &mut *playback;

    for terrain in terrain {
        let view = view.and_then(|mut view| {
            view.camera_from_local *= transforms.get(terrain.entity).ok()?.to_matrix();
            Some(view)
        });
        let restore = view.is_none() && terrain.view.is_some();
        if !prepare_for_camera {
            // Modern lighting draws the whole terrain, so all of its texture animations play.
            commands
                .entity(terrain.entity)
                .try_insert(crate::terrain::TextureAdmission(true));
        }
        if !update_grid && !restore && terrain.view == view {
            continue;
        }
        if let Some(view) = view {
            let key = (view.camera_from_local, view.scale);
            if camera_grid.view != Some(key) || camera_grid.positions.len() != grid.len() {
                camera_grid.positions.clear();
                camera_grid.positions.extend(
                    grid.iter().map(|&position| {
                        camera_point(view.camera_from_local, view.scale, position)
                    }),
                );
                camera_grid.view = Some(key);
            }
            let prepared = crate::terrain::update(
                &mut terrain.source,
                &terrain.vertices,
                crate::terrain::Grid {
                    window,
                    local: grid,
                    camera: &camera_grid.positions,
                    normals,
                    rgb,
                    water: water.map(|w| w.animated_vertices.as_slice()),
                },
                view,
                &mut preparation,
            );
            commands
                .entity(terrain.entity)
                .insert(crate::terrain::TextureAdmission(prepared.texture_admitted));
            commands.entity(terrain.entity).insert(if prepared.visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
            if prepared.visible
                && let Some(mut mesh) = meshes.get_mut(&terrain.animated)
            {
                std::mem::swap(&mut *mesh, &mut terrain.source.prepared);
            }
            terrain.view = Some(view);
            continue;
        }
        if restore {
            commands
                .entity(terrain.entity)
                .insert(crate::terrain::TextureAdmission(!prepare_for_camera));
            terrain.view = None;
            commands
                .entity(terrain.entity)
                .insert(Visibility::Inherited);
            if let Some(original) = meshes.get(&terrain.original).cloned()
                && let Some(mut mesh) = meshes.get_mut(&terrain.animated)
            {
                *mesh = original;
            }
        }
        if wave_tick {
            write_wave_window(
                terrain,
                &mut meshes,
                &layers,
                window,
                grid,
                normals,
                lighting,
            );
            continue;
        }
        write_whole_mesh(terrain, &mut meshes, &layers, grid, normals, lighting);
    }
}

/// Between full updates only the wave window changes: write just its vertices. The island
/// terrain is one mesh of about 300k vertices, so recolouring and comparing all of them on
/// every frame cost more than the waves.
fn write_wave_window(
    terrain: &TerrainMesh,
    meshes: &mut Assets<Mesh>,
    layers: &Query<&RenderLayers>,
    window: crate::terrain::Window,
    grid: &[[f32; 3]],
    normals: &[[f32; 3]],
    lighting: Option<&cyrus_assets::environment::TerrainLighting>,
) {
    let moved: Vec<_> = terrain
        .vertices
        .iter()
        .enumerate()
        .filter(|&(_, &vertex)| window.wave_contains(vertex))
        .collect();
    fn current(mesh: &Mesh, attribute: bevy::mesh::MeshVertexAttribute) -> Option<&[[f32; 3]]> {
        match mesh.attribute(attribute) {
            Some(VertexAttributeValues::Float32x3(values)) => Some(values),
            _ => None,
        }
    }
    let still = meshes.get(&terrain.animated).is_none_or(|mesh| {
        let (Some(positions), Some(mesh_normals)) = (
            current(mesh, Mesh::ATTRIBUTE_POSITION),
            current(mesh, Mesh::ATTRIBUTE_NORMAL),
        ) else {
            return true;
        };
        moved.iter().all(|&(index, &vertex)| {
            positions.get(index) == Some(&grid[vertex])
                && mesh_normals.get(index) == Some(&normals[vertex])
        })
    });
    if moved.is_empty() || still {
        return;
    }
    let Some(mut mesh) = meshes.get_mut(&terrain.animated) else {
        return;
    };
    mesh.asset_usage = crate::animation::private_mesh_usage(layers.get(terrain.entity).ok());
    if let Ok(VertexAttributeValues::Float32x3(positions)) =
        mesh.try_attribute_mut(Mesh::ATTRIBUTE_POSITION)
    {
        for &(index, &vertex) in &moved {
            positions[index] = grid[vertex];
        }
    }
    if let Ok(VertexAttributeValues::Float32x3(mesh_normals)) =
        mesh.try_attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        for &(index, &vertex) in &moved {
            mesh_normals[index] = normals[vertex];
        }
    }
    if let Some(lighting) = lighting
        && let Ok(VertexAttributeValues::Float32x4(colors)) =
            mesh.try_attribute_mut(Mesh::ATTRIBUTE_COLOR)
    {
        for &(index, &vertex) in &moved {
            colors[index] = lighting.color(normals[vertex]);
        }
    }
}

/// Writes a terrain mesh's positions, normals and colours from the grid, unless they already match.
fn write_whole_mesh(
    terrain: &TerrainMesh,
    meshes: &mut Assets<Mesh>,
    layers: &Query<&RenderLayers>,
    grid: &[[f32; 3]],
    normals: &[[f32; 3]],
    lighting: Option<&cyrus_assets::environment::TerrainLighting>,
) {
    let colors = lighting.map(|lighting| {
        terrain
            .vertices
            .iter()
            .map(|&vertex| lighting.color(normals[vertex]))
            .collect::<Vec<_>>()
    });
    // Most chunks hold no moving water. Writing one re-uploads it, and under ray tracing
    // rebuilds its stand-ins and acceleration structure, so unchanged chunks are left alone.
    if meshes
        .get(&terrain.animated)
        .is_some_and(|mesh| unchanged(mesh, &terrain.vertices, grid, normals, colors.as_deref()))
    {
        return;
    }
    let Some(mut mesh) = meshes.get_mut(&terrain.animated) else {
        return;
    };
    mesh.asset_usage = crate::animation::private_mesh_usage(layers.get(terrain.entity).ok());
    if let Some(colors) = colors {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    if let Ok(VertexAttributeValues::Float32x3(positions)) =
        mesh.try_attribute_mut(Mesh::ATTRIBUTE_POSITION)
    {
        for (position, &vertex) in positions.iter_mut().zip(&terrain.vertices) {
            *position = grid[vertex];
        }
    }
    if let Ok(VertexAttributeValues::Float32x3(mesh_normals)) =
        mesh.try_attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        for (normal, &vertex) in mesh_normals.iter_mut().zip(&terrain.vertices) {
            *normal = normals[vertex];
        }
    }
}

/// Puts the source meshes back on the terrain entities this playback animated.
fn restore_source_meshes(
    playback: &WaterPlayback,
    entities: &mut Query<(Entity, &mut Mesh3d)>,
    commands: &mut Commands,
    meshes: &Assets<Mesh>,
) {
    for terrain in &playback.terrain {
        if let Ok((_, mut mesh)) = entities.get_mut(terrain.entity)
            && mesh.0 == terrain.animated
        {
            mesh.0 = terrain.original.clone();
            commands
                .entity(terrain.entity)
                .insert(Visibility::Inherited)
                .remove::<crate::animation::PrivateMesh>();
            if let Some(bounds) = meshes.get(&terrain.original).and_then(Mesh::get_aabb) {
                commands.entity(terrain.entity).insert(bounds);
            }
        }
    }
}

/// A faithful wave tick inside an unchanged window moves only the window's animated vertices;
/// everything else keeps the values the last complete update gave it.
fn advance_wave_tick(
    playback: &mut WaterPlayback,
    water: &Water,
    window: crate::terrain::Window,
    ticks: u64,
    heights: &cyrus_assets::environment::TerrainHeights,
    lighting: Option<&cyrus_assets::environment::TerrainLighting>,
    player_scene: &PlayerTerrain,
) {
    playback.tick = Some(ticks);
    for vertex in window.faithful_vertices() {
        if water.animated_vertices[vertex] {
            playback.engine_heights[vertex] =
                wave_height(water, vertex, ticks, heights.heights[vertex]);
        }
    }
    publish_heights(player_scene, window, &playback.engine_heights);
    let moved: Vec<_> = window
        .vertices()
        .filter(|&vertex| water.animated_vertices[vertex])
        .collect();
    for &vertex in &moved {
        playback.grid[vertex][1] =
            -wave_height(water, vertex, ticks, heights.heights[vertex]) / 20.0;
    }
    let WaterPlayback {
        grid,
        normals,
        dirty_normals,
        rgb,
        camera,
        ..
    } = &mut *playback;
    for vertex in window.vertices().filter(|&vertex| dirty_normals[vertex]) {
        normals[vertex] = crate::lighting::grid_vertex_normal(grid, heights.side, vertex);
        rgb[vertex] = lighting.map_or([255.0; 3], |l| l.rgb(normals[vertex]));
    }
    if let Some((camera_from_local, scale)) = camera.view {
        for &vertex in &moved {
            camera.positions[vertex] = camera_point(camera_from_local, scale, grid[vertex]);
        }
    }
}

/// A complete grid update: engine heights, the wave surface, normals and vertex colours.
#[allow(clippy::too_many_arguments)] // One update shares the wave inputs, the window and the height consumer.
fn rebuild_grid(
    playback: &mut WaterPlayback,
    water: Option<&Water>,
    surface: Surface,
    window: crate::terrain::Window,
    ticks: u64,
    heights: &cyrus_assets::environment::TerrainHeights,
    lighting: Option<&cyrus_assets::environment::TerrainLighting>,
    rebuild: bool,
    player_scene: &PlayerTerrain,
) {
    playback.camera.view = None;
    if water.is_some()
        && surface == Surface::Original
        && (rebuild || playback.tick.is_none() || playback.surface != surface)
    {
        playback.normals = crate::lighting::grid_normals(&playback.base, heights.side);
    }
    playback.tick = Some(ticks);
    playback.surface = surface;
    playback.engine_heights = engine_heights(water, window, ticks, &heights.heights);
    publish_heights(player_scene, window, &playback.engine_heights);
    let mut grid = playback.base.clone();
    if let (Surface::Original, Some(water)) = (surface, water) {
        for (vertex, position) in grid.iter_mut().enumerate() {
            if water.animated_vertices[vertex] && window.contains(vertex) {
                position[1] = -wave_height(water, vertex, ticks, heights.heights[vertex]) / 20.0;
            }
        }
    }
    let normals = crate::lighting::grid_normals(&grid, heights.side);
    if water.is_some() && surface == Surface::Original {
        // Every changed face is admitted; unmarked vertex normals retain the base grid's values.
        for (vertex, normal) in normals.into_iter().enumerate() {
            if window.contains(vertex) && playback.dirty_normals[vertex] {
                playback.normals[vertex] = normal;
            }
        }
    } else {
        playback.normals = normals;
    }
    playback.rgb = playback
        .normals
        .iter()
        .map(|&normal| lighting.map_or([255.0; 3], |l| l.rgb(normal)))
        .collect();
    playback.grid = grid;
}

/// Whether a world-space terrain chunk already holds these grid positions, normals and colours.
fn unchanged(
    mesh: &Mesh,
    vertices: &[usize],
    grid: &[[f32; 3]],
    normals: &[[f32; 3]],
    colors: Option<&[[f32; 4]]>,
) -> bool {
    let matches = |attribute, values: &[[f32; 3]]| match mesh.attribute(attribute) {
        Some(VertexAttributeValues::Float32x3(current)) => current
            .iter()
            .zip(vertices)
            .all(|(current, &vertex)| *current == values[vertex]),
        // Nothing to write into.
        _ => true,
    };
    let colors_match = colors.is_none_or(|colors| {
        matches!(
            mesh.attribute(Mesh::ATTRIBUTE_COLOR),
            Some(VertexAttributeValues::Float32x4(current)) if current.as_slice() == colors
        )
    });
    colors_match
        && matches(Mesh::ATTRIBUTE_POSITION, grid)
        && matches(Mesh::ATTRIBUTE_NORMAL, normals)
}

impl WaterPlayback {
    /// Whether these bindings belong to the requested environment, rather than a retiring world.
    pub fn owns_environment(&self, environment: AssetId<Environment>) -> bool {
        self.source == Some(environment)
    }
    /// Retained, unclipped terrain source meshes for read-only presentation consumers.
    /// Entities and handles belong to this playback world and expire on replacement.
    pub fn source_meshes(&self) -> impl Iterator<Item = (Entity, &Handle<Mesh>)> {
        self.terrain
            .iter()
            .map(|terrain| (terrain.entity, &terrain.original))
    }
}

#[cfg(test)]
mod tests;
