//! Off-live replacement of terrain history and its projected mesh presentation.
use super::Surface;
use super::WaterPlayback;
use anyhow::{Context, Result, ensure};
use bevy::prelude::{Assets, Entity, Handle, Mesh, Mesh3d, Vec3, Visibility, World};
use cyrus_assets::environment::Environment;
use serde::{Deserialize, Serialize};

/// Opaque terrain history. Runtime entities and asset handles are supplied anew.
/// Capture this together with texture playback and the presentation clock after
/// deferred mesh visibility and admission writes have completed.
#[derive(Clone, Serialize, Deserialize)]
pub struct TerrainPlaybackSnapshot {
    version: u32,
    environment: [u8; 32],
    base: [u8; 32],
    tick: Option<u64>,
    window: Option<crate::terrain::Window>,
    surface: Surface,
    grid: Vec<[f32; 3]>,
    engine_heights: Vec<f32>,
    normals: Vec<[f32; 3]>,
    dirty_normals: Vec<bool>,
    rgb: Vec<[f32; 3]>,
    meshes: Vec<MeshHistory>,
}

#[derive(Clone, Serialize, Deserialize)]
struct MeshHistory {
    source: [u8; 32],
    mapping: [u8; 32],
    view: Option<crate::terrain::View>,
    visible: bool,
    admitted: bool,
    water_attribute: bool,
}

/// One prepared mesh publication. The aggregate commits these together with the
/// resource and all other session replacements before render systems resume.
pub struct TerrainMeshReplacement {
    /// Fresh scene entity, explicitly bound to its saved ordinal.
    pub entity: Entity,
    /// Private animated mesh handle already allocated by off-live preparation.
    pub handle: Handle<Mesh>,
    /// Replacement geometry, without changes to live asset storage.
    pub mesh: Mesh,
    /// Exact saved visibility at the completed boundary.
    pub visibility: Visibility,
    /// Retained texture admission, independent of raster visibility.
    pub texture_admitted: bool,
}

/// Validated terrain replacement, with no writes to live resources or assets.
pub struct TerrainCandidate {
    playback: WaterPlayback,
    meshes: Vec<TerrainMeshReplacement>,
}

impl TerrainCandidate {
    /// Transfer both owners to the aggregate's coordinated publication boundary.
    pub fn into_parts(self) -> (WaterPlayback, Vec<TerrainMeshReplacement>) {
        (self.playback, self.meshes)
    }
}

fn digest(value: &impl Serialize) -> Result<[u8; 32]> {
    Ok(*blake3::hash(&serde_json::to_vec(value)?).as_bytes())
}

impl WaterPlayback {
    /// Saved mesh ordinals follow this order. The aggregate establishes matching
    /// fresh entities from scene identity, never by reusing saved entity IDs.
    pub fn terrain_entities(&self) -> Vec<Entity> {
        self.terrain.iter().map(|terrain| terrain.entity).collect()
    }

    /// Capture only a settled terrain update. The environment must be the one
    /// independently validated by the aggregate for this bound world.
    pub fn snapshot_playback(
        &self,
        environment: &Environment,
        world: &World,
    ) -> Result<TerrainPlaybackSnapshot> {
        let mut meshes = Vec::with_capacity(self.terrain.len());
        for terrain in &self.terrain {
            let entity = terrain.entity;
            ensure!(
                world
                    .get::<Mesh3d>(entity)
                    .is_some_and(|mesh| mesh.0 == terrain.animated),
                "terrain {entity}: animated mesh is not bound"
            );
            let visible = match world.get::<Visibility>(entity) {
                Some(Visibility::Inherited) => true,
                Some(Visibility::Hidden) => false,
                _ => anyhow::bail!("terrain {entity}: unsupported or missing visibility"),
            };
            meshes.push(MeshHistory {
                source: terrain.source.fingerprint()?,
                mapping: digest(&terrain.vertices)?,
                water_attribute: world
                    .get_resource::<Assets<Mesh>>()
                    .with_context(|| format!("terrain {entity}: mesh assets unavailable"))?
                    .get(&terrain.animated)
                    .with_context(|| format!("terrain {entity}: animated mesh unavailable"))?
                    .attribute(Mesh::ATTRIBUTE_UV_1)
                    .is_some(),
                view: terrain.view,
                visible,
                admitted: world
                    .get::<crate::terrain::TextureAdmission>(entity)
                    .is_some_and(|admission| admission.0),
            });
        }
        let saved = TerrainPlaybackSnapshot {
            version: 2,
            environment: digest(environment)?,
            base: digest(&self.base)?,
            tick: self.tick,
            window: self.window,
            surface: self.surface,
            grid: self.grid.clone(),
            engine_heights: self.engine_heights.clone(),
            normals: self.normals.clone(),
            dirty_normals: self.dirty_normals.clone(),
            rgb: self.rgb.clone(),
            meshes,
        };
        validate(&saved, self, environment)?;
        Ok(saved)
    }

    /// Consume independently prepared terrain and explicitly bind saved ordinals
    /// to fresh entities. Geometry is rebuilt from retained history without a
    /// wave, clock or normal update. Failure leaves live assets untouched.
    pub fn from_snapshot(
        mut prepared: Self,
        environment: &Environment,
        snapshot: TerrainPlaybackSnapshot,
        bindings: &[Entity],
        meshes: &Assets<Mesh>,
    ) -> Result<TerrainCandidate> {
        validate(&snapshot, &prepared, environment)?;
        ensure!(
            bindings.len() == snapshot.meshes.len(),
            "terrain replacement binding census differs"
        );
        let mut ordered = Vec::with_capacity(bindings.len());
        for (&entity, saved) in bindings.iter().zip(&snapshot.meshes) {
            let index = prepared
                .terrain
                .iter()
                .position(|terrain| terrain.entity == entity)
                .with_context(|| {
                    format!("terrain {entity}: missing or duplicate replacement binding")
                })?;
            let mut terrain = prepared.terrain.remove(index);
            ensure!(
                terrain.source.fingerprint()? == saved.source
                    && digest(&terrain.vertices)? == saved.mapping,
                "terrain {entity}: prepared mesh source or grid mapping differs"
            );
            terrain.view = saved.view;
            ordered.push(terrain);
        }
        prepared.terrain = ordered;
        prepared.tick = snapshot.tick;
        prepared.window = snapshot.window;
        prepared.surface = snapshot.surface;
        prepared.grid = snapshot.grid;
        prepared.engine_heights = snapshot.engine_heights;
        prepared.normals = snapshot.normals;
        prepared.dirty_normals = snapshot.dirty_normals;
        prepared.rgb = snapshot.rgb;
        let mut replacements = Vec::with_capacity(bindings.len());
        let mut scratch = crate::terrain::Preparation::default();
        let water = environment
            .water
            .as_ref()
            .filter(|water| water.parameters[0] != 0.0);
        for (terrain, saved) in prepared.terrain.iter_mut().zip(snapshot.meshes) {
            let original = meshes.get(&terrain.original).with_context(|| {
                format!("terrain {}: original mesh unavailable", terrain.entity)
            })?;
            let mesh = if let Some(view) = saved.view {
                let camera: Vec<_> = prepared
                    .grid
                    .iter()
                    .map(|&position| {
                        let p = view
                            .camera_from_local
                            .transform_point3(Vec3::from(position))
                            * 20.0;
                        [p.x * view.scale.x, p.y * view.scale.y, -p.z]
                    })
                    .collect();
                ensure!(
                    camera.iter().flatten().all(|v| v.is_finite()),
                    "terrain {}: projected grid overflows",
                    terrain.entity
                );
                let result = crate::terrain::update(
                    &mut terrain.source,
                    &terrain.vertices,
                    crate::terrain::Grid {
                        window: prepared
                            .window
                            .context("terrain replacement window missing")?,
                        local: &prepared.grid,
                        camera: &camera,
                        normals: &prepared.normals,
                        rgb: &prepared.rgb,
                        water: water.map(|water| water.animated_vertices.as_slice()),
                    },
                    view,
                    &mut scratch,
                );
                ensure!(
                    result.visible == saved.visible && result.texture_admitted == saved.admitted,
                    "terrain {}: saved visibility or admission differs from retained view",
                    terrain.entity
                );
                terrain.source.prepared.clone()
            } else {
                ensure!(
                    saved.visible,
                    "terrain {}: unprojected visibility invalid",
                    terrain.entity
                );
                let mut mesh = original.clone();
                if saved.water_attribute {
                    mesh.insert_attribute(
                        Mesh::ATTRIBUTE_UV_1,
                        prepared.shore.channel(water, original, &terrain.vertices),
                    );
                }
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_POSITION,
                    terrain
                        .vertices
                        .iter()
                        .map(|&i| prepared.grid[i])
                        .collect::<Vec<_>>(),
                );
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_NORMAL,
                    terrain
                        .vertices
                        .iter()
                        .map(|&i| prepared.normals[i])
                        .collect::<Vec<_>>(),
                );
                if let Some(lighting) = &environment.terrain_lighting {
                    mesh.insert_attribute(
                        Mesh::ATTRIBUTE_COLOR,
                        terrain
                            .vertices
                            .iter()
                            .map(|&i| lighting.color(prepared.normals[i]))
                            .collect::<Vec<_>>(),
                    );
                }
                mesh
            };
            replacements.push(TerrainMeshReplacement {
                entity: terrain.entity,
                handle: terrain.animated.clone(),
                mesh,
                visibility: if saved.visible {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                },
                texture_admitted: saved.admitted,
            });
        }
        Ok(TerrainCandidate {
            playback: prepared,
            meshes: replacements,
        })
    }
}

fn validate(
    saved: &TerrainPlaybackSnapshot,
    prepared: &WaterPlayback,
    environment: &Environment,
) -> Result<()> {
    environment.validate()?;
    ensure!(
        saved.version == 2,
        "terrain snapshot version {} unsupported",
        saved.version
    );
    ensure!(
        saved.environment == digest(environment)?,
        "terrain environment differs"
    );
    ensure!(
        saved.base == digest(&prepared.base)?,
        "terrain base grid differs"
    );
    ensure!(
        saved.meshes.len() == prepared.terrain.len(),
        "terrain prepared mesh census differs"
    );
    let water = environment
        .water
        .as_ref()
        .filter(|water| water.parameters[0] != 0.0);
    let side = environment
        .terrain_heights
        .as_ref()
        .map(|terrain| terrain.side);
    let Some(side) = side else {
        ensure!(
            saved.meshes.is_empty()
                && prepared.base.is_empty()
                && saved.grid.is_empty()
                && saved.engine_heights.is_empty()
                && saved.normals.is_empty()
                && saved.rgb.is_empty()
                && saved.dirty_normals.is_empty()
                && saved.tick.is_none()
                && saved.window.is_none(),
            "terrain history present in an environment without terrain"
        );
        return Ok(());
    };
    let count = side
        .checked_mul(side)
        .context("terrain grid size overflow")?;
    ensure!(
        !saved.meshes.is_empty() && prepared.source.is_some(),
        "terrain update has not settled"
    );
    let tick = saved.tick.context("terrain update has not settled")?;
    let window = saved.window.context("terrain snapshot window missing")?;
    window.validate(side)?;
    ensure!(
        prepared.base.len() == count
            && saved.grid.len() == count
            && saved.engine_heights.len() == count
            && saved.normals.len() == count
            && saved.rgb.len() == count,
        "terrain history grid lengths differ"
    );
    ensure!(
        saved.dirty_normals.len() == water.map_or(0, |_| count),
        "terrain dirty-normal census differs"
    );
    if let Some(water) = water {
        ensure!(
            saved.dirty_normals == super::dirty_normals(water, window),
            "terrain dirty-normal admission differs"
        );
    }
    ensure!(
        saved.grid.iter().flatten().all(|v| v.is_finite())
            && saved
                .normals
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() <= 1.01)
            && saved
                .rgb
                .iter()
                .flatten()
                .all(|v| v.is_finite() && (0.0..=255.0).contains(v)),
        "terrain history contains invalid geometry or lighting"
    );
    let heights = environment
        .terrain_heights
        .as_ref()
        .context("terrain heights unavailable")?;
    for (i, &base) in heights.heights.iter().enumerate() {
        let expected = water
            .filter(|w| w.animated_vertices[i] && window.faithful_contains(i))
            .map_or(base, |w| super::wave_height(w, i, tick, base));
        ensure!(
            saved.engine_heights[i].to_bits() == expected.to_bits(),
            "terrain grid vertex {i}: retained engine height differs from saved phase/source"
        );
        if saved.surface == Surface::Original {
            let rendered = water
                .filter(|w| w.animated_vertices[i] && window.contains(i))
                .map_or(base, |w| super::wave_height(w, i, tick, base));
            ensure!(
                saved.grid[i][1] == -rendered / 20.0,
                "terrain grid vertex {i}: mesh height differs from engine height"
            );
        }
    }
    for (i, (position, base)) in saved.grid.iter().zip(&prepared.base).enumerate() {
        ensure!(
            position[0] == base[0] && position[2] == base[2],
            "terrain grid vertex {i}: horizontal coordinates differ"
        );
        let amplitude = water
            .filter(|water| water.animated_vertices[i] && window.contains(i))
            .map_or(0.0, |water| water.parameters[0].abs() * 1.5 / 20.0);
        ensure!(
            saved.surface == Surface::Original
                || (position[1] >= base[1] - amplitude && position[1] <= base[1] + amplitude),
            "terrain grid vertex {i}: height outside authored wave range"
        );
        let expected = environment
            .terrain_lighting
            .as_ref()
            .map_or([255.0; 3], |lighting| lighting.rgb(saved.normals[i]));
        ensure!(
            saved.rgb[i] == expected,
            "terrain grid vertex {i}: retained lighting differs from normal"
        );
    }
    for terrain in &prepared.terrain {
        ensure!(
            terrain.vertices.iter().all(|&i| i < count),
            "terrain {}: prepared grid mapping out of range",
            terrain.entity
        );
    }
    for saved in &saved.meshes {
        if let Some(view) = saved.view {
            ensure!(
                view.camera_from_local.is_finite()
                    && view.camera_from_local.determinant().is_finite()
                    && view.camera_from_local.determinant() != 0.0
                    && view.scale.is_finite()
                    && view.scale.x != 0.0
                    && view.scale.y != 0.0
                    && view.viewport.iter().all(|v| v.is_finite() && *v > 0.0)
                    && view.clipping[0].is_finite()
                    && view.clipping[0] > 0.0
                    && view.clipping[1].is_finite()
                    && view.clipping[1] > view.clipping[0],
                "terrain saved projection invalid"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
