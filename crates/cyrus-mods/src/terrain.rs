//! Bounded, revision-scoped reads of retained terrain geometry and installed image pixels.
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use cyrus_render::{WaterPlayback, fog::geometry::terrain_texture};
use cyrus_script::script::ScriptActors;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};
use wasvy::prelude::*;

// Internal acceleration cells, in scene units; this never changes query ownership or order.
const INDEX_CELL: f32 = 32.0;
fn cell(value: f32) -> i32 {
    (value / INDEX_CELL).floor() as i32
}

#[derive(Clone, Reflect)]
enum SnapshotFailure {
    Unsupported,
    OverBudget,
}

#[derive(Clone, Reflect)]
struct Tile {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Snapshot shared read-only by guests. No camera-clipped meshes are exposed.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Terrain {
    revision: u64,
    ready: bool,
    failure: Option<SnapshotFailure>,
    triangles: Vec<Vec<f32>>,
    cells: BTreeMap<(i32, i32), Vec<usize>>,
    #[reflect(ignore)]
    requested: AtomicBool,
    tiles: Vec<Tile>,
    world: Option<(u32, u64)>,
    entities: Vec<Entity>,
}
#[wasvy::methods]
impl Terrain {
    /// 0 ready, 1 loading, 2 no world/terrain, 3 stale, 4 unsupported, 5 over budget.
    pub fn status(&self, revision: u64) -> u32 {
        self.requested.store(true, Ordering::Relaxed);
        if self.world.is_none() || self.entities.is_empty() {
            2
        } else if let Some(failure) = &self.failure {
            match failure {
                SnapshotFailure::Unsupported => 4,
                SnapshotFailure::OverBudget => 5,
            }
        } else if !self.ready {
            1
        } else if revision != self.revision {
            3
        } else {
            0
        }
    }
    pub fn revision(&self) -> Option<u64> {
        self.requested.store(true, Ordering::Relaxed);
        self.ready.then_some(self.revision)
    }
    /// Bounds are [min x,min z,max x,max z]. Each record is texture, stable triangle
    /// index, then three corners of [scene x,y,z,u,v]. At most 512 records per page.
    pub fn triangles(
        &self,
        revision: u64,
        bounds: Vec<f32>,
        offset: u32,
        limit: u32,
    ) -> Option<Vec<f32>> {
        self.requested.store(true, Ordering::Relaxed);
        let [x, z, right, bottom]: [f32; 4] = bounds.try_into().ok()?;
        if !self.ready
            || revision != self.revision
            || limit == 0
            || limit > 512
            || ![x, z, right, bottom].iter().all(|v| v.is_finite())
            || right < x
            || bottom < z
            || right - x > 512.0
            || bottom - z > 512.0
        {
            return None;
        }
        Some(
            self.matches([x, z, right, bottom])
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .flat_map(|i| self.triangles[i].iter().copied())
                .collect(),
        )
    }

    pub fn dimensions(&self, revision: u64, texture: u32) -> Option<Vec<u32>> {
        self.requested.store(true, Ordering::Relaxed);
        if !self.ready || revision != self.revision {
            return None;
        }
        let tile = self.tiles.get(texture as usize)?;
        Some(vec![tile.width, tile.height])
    }
    pub fn pixels(
        &self,
        revision: u64,
        texture: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Option<Vec<u8>> {
        self.requested.store(true, Ordering::Relaxed);
        if !self.ready
            || revision != self.revision
            || width == 0
            || height == 0
            || u64::from(width) * u64::from(height) > 65536
        {
            return None;
        }
        let tile = self.tiles.get(texture as usize)?;
        if x.checked_add(width)? > tile.width || y.checked_add(height)? > tile.height {
            return None;
        }
        Some(
            (y..y + height)
                .flat_map(|row| {
                    let start = ((row * tile.width + x) * 4) as usize;
                    tile.pixels[start..start + (width * 4) as usize]
                        .iter()
                        .copied()
                })
                .collect(),
        )
    }
}

impl Terrain {
    fn rebuild_index(&mut self) {
        self.cells.clear();
        for (i, t) in self.triangles.iter().enumerate() {
            let x = (t[2] + t[7] + t[12]) / 3.0;
            let z = (t[4] + t[9] + t[14]) / 3.0;
            self.cells.entry((cell(x), cell(z))).or_default().push(i);
        }
    }
    fn candidates(&self, [x, z, right, bottom]: [f32; 4]) -> Vec<usize> {
        let mut candidates = Vec::new();
        for cx in cell(x)..=cell(right) {
            for cz in cell(z)..=cell(bottom) {
                if let Some(indices) = self.cells.get(&(cx, cz)) {
                    candidates.extend(indices);
                }
            }
        }
        candidates.sort_unstable();
        candidates
    }
    fn matches(&self, bounds: [f32; 4]) -> Vec<usize> {
        let [x, z, right, bottom] = bounds;
        self.candidates(bounds)
            .into_iter()
            .filter(|&i| {
                let t = &self.triangles[i];
                let cx = (t[2] + t[7] + t[12]) / 3.0;
                let cz = (t[4] + t[9] + t[14]) / 3.0;
                cx >= x && cx < right && cz >= z && cz < bottom
            })
            .collect()
    }
    fn read_tile(
        &mut self,
        world: &World,
        texture: Handle<Image>,
        handles: &mut Vec<Handle<Image>>,
    ) -> Option<usize> {
        if let Some(index) = handles.iter().position(|h| h == &texture) {
            return Some(index);
        }
        let image = world.resource::<Assets<Image>>().get(&texture)?;
        let size = image.size();
        if size.x == 0 || size.y == 0 || size.x > 512 || size.y > 512 || handles.len() >= 256 {
            self.failure = Some(SnapshotFailure::OverBudget);
            return None;
        }
        let mut pixels = Vec::with_capacity((size.x * size.y * 4) as usize);
        for y in 0..size.y {
            for x in 0..size.x {
                let Ok(color) = image.get_color_at(x, y) else {
                    self.failure = Some(SnapshotFailure::Unsupported);
                    return None;
                };
                pixels.extend(Srgba::from(color).to_u8_array());
            }
        }
        self.tiles.push(Tile {
            width: size.x,
            height: size.y,
            pixels,
        });
        handles.push(texture);
        Some(handles.len() - 1)
    }
    fn read_mesh(
        &mut self,
        world: &World,
        entity: Entity,
        handle: Handle<Mesh>,
        tile: usize,
    ) -> bool {
        let Some(mesh) = world.resource::<Assets<Mesh>>().get(&handle) else {
            return false;
        };
        let Some(positions) = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|v| v.as_float3())
        else {
            self.failure = Some(SnapshotFailure::Unsupported);
            return false;
        };
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            self.failure = Some(SnapshotFailure::Unsupported);
            return false;
        };
        let transform = world
            .get::<GlobalTransform>(entity)
            .copied()
            .unwrap_or_default();
        let indices: Vec<_> = mesh
            .indices()
            .map(|i| i.iter().collect())
            .unwrap_or_else(|| (0..positions.len()).collect());
        for tri in indices.as_chunks::<3>().0 {
            let mut record = vec![tile as f32, self.triangles.len() as f32];
            for &index in tri {
                let (Some(point), Some(uv)) = (positions.get(index), uvs.get(index)) else {
                    return false;
                };
                record.extend(transform.transform_point(Vec3::from(*point)).to_array());
                record.extend(uv);
            }
            if record.len() == 17 {
                if self.triangles.len() >= 1_000_000 {
                    self.failure = Some(SnapshotFailure::OverBudget);
                    return false;
                }
                if record.iter().any(|v| !v.is_finite()) {
                    self.failure = Some(SnapshotFailure::Unsupported);
                    return false;
                }
                self.triangles.push(record);
            }
        }
        true
    }
    fn read_sources(&mut self, world: &World, sources: Vec<(Entity, Handle<Mesh>)>) -> bool {
        let mut handles = Vec::new();
        for (entity, handle) in sources {
            let Some(texture) = terrain_texture(world, entity) else {
                return false;
            };
            let Some(tile) = self.read_tile(world, texture, &mut handles) else {
                return false;
            };
            if !self.read_mesh(world, entity, handle, tile) {
                return false;
            }
        }
        true
    }
}

/// Refresh only when the world or retained mesh bindings change. Runs before guest Update.
pub(crate) fn publish(world: &mut World) {
    let identity = world
        .get_resource::<ScriptActors>()
        .and_then(|a| a.current.as_ref())
        .map(|w| (w.world, w.generation()));
    let sources: Vec<_> = world
        .get_resource::<WaterPlayback>()
        .filter(|playback| {
            world
                .get_resource::<cyrus_render::environment::EnvironmentRequest>()
                .is_some_and(|request| playback.owns_environment(request.0.id()))
        })
        .map(|w| w.source_meshes().map(|(e, h)| (e, h.clone())).collect())
        .unwrap_or_default();
    let entities: Vec<_> = sources.iter().map(|(e, _)| *e).collect();
    let mut query = world.query::<&mut Terrain>();
    let Some(host) = query.iter(world).next() else {
        return;
    };
    let requested = host.requested.swap(false, Ordering::Relaxed);
    // A prepared revision remains valid until its source bindings or world change.
    if host.world == identity && host.entities == entities && (host.ready || host.failure.is_some())
    {
        return;
    }
    if !requested {
        if let Some(mut host) = query.iter_mut(world).next() {
            *host = Terrain {
                world: identity,
                revision: host.revision,
                ..default()
            };
        }
        return;
    }
    let revision = host.revision.wrapping_add(1);
    let mut snapshot = Terrain {
        world: identity,
        revision,
        entities,
        ..default()
    };
    if identity.is_some() && !sources.is_empty() {
        let complete = snapshot.read_sources(world, sources);
        snapshot.ready = complete && snapshot.failure.is_none();
        if snapshot.failure.is_some() {
            warn!(
                "mods terrain: unsupported or over-budget snapshot for world {:?}",
                snapshot.world
            );
        }
        if complete {
            snapshot.rebuild_index();
            info!(
                "mods terrain: world {:?}, revision {}, {} triangles, {} textures",
                snapshot.world,
                revision,
                snapshot.triangles.len(),
                snapshot.tiles.len()
            );
        }
    }
    if let Some(mut host) = query.iter_mut(world).next() {
        *host = snapshot;
    }
}

#[cfg(test)]
impl Terrain {
    pub(crate) fn fixture() -> Self {
        let mut terrain = Terrain {
            revision: 1,
            ready: true,
            triangles: vec![vec![
                0., 0., 0., 0., 0., 0., 0., 4., 0., 0., 1., 0., 0., 0., 4., 0., 1.,
            ]],
            tiles: vec![Tile {
                width: 2,
                height: 2,
                pixels: [40, 120, 50, 255].repeat(4),
            }],
            ..default()
        };
        terrain.rebuild_index();
        terrain
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_preserve_rotated_uvs_and_assign_chunk_edges_once() {
        let triangle = vec![
            0., 7., 24., 0., 0., 1., 0., 24., 0., 3., 0., 0., 27., 0., 0., 1., 1.,
        ];
        let mut host = Terrain {
            revision: 3,
            ready: true,
            triangles: vec![triangle.clone()],
            tiles: vec![Tile {
                width: 2,
                height: 1,
                pixels: vec![1, 2, 3, 255, 4, 5, 6, 255],
            }],
            ..default()
        };
        host.rebuild_index();
        assert_eq!(
            host.triangles(3, vec![24., 0., 48., 24.], 0, 512),
            Some(triangle)
        );
        assert_eq!(
            host.triangles(3, vec![0., 0., 24., 24.], 0, 512),
            Some(vec![])
        );
        assert_eq!(
            host.triangles(3, vec![24., 0., 48., 24.], 1, 512),
            Some(vec![])
        );
        assert_eq!(host.triangles(2, vec![24., 0., 48., 24.], 0, 512), None);
        assert_eq!(host.pixels(3, 0, 1, 0, 1, 1), Some(vec![4, 5, 6, 255]));
        assert_eq!(host.pixels(3, 0, 2, 0, 1, 1), None);
        assert_eq!(host.pixels(3, 0, u32::MAX, 0, 1, 1), None);
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    #[test]
    fn indexed_pages_match_linear_order_without_visiting_the_whole_snapshot() {
        let mut terrain = Terrain::fixture();
        let source = terrain.triangles[0].clone();
        terrain.triangles = (0..4096)
            .map(|i| {
                let mut t = source.clone();
                t[1] = i as f32;
                for j in [2, 7, 12] {
                    t[j] += i as f32 * INDEX_CELL;
                }
                t
            })
            .collect();
        terrain.rebuild_index();
        for bounds in [[0., 0., 64., 4.], [-1., -1., 1., 1.], [64., 0., 128., 4.]] {
            let [x, z, r, b] = bounds;
            let expected: Vec<_> = terrain
                .triangles
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    let cx = (t[2] + t[7] + t[12]) / 3.;
                    let cz = (t[4] + t[9] + t[14]) / 3.;
                    cx >= x && cx < r && cz >= z && cz < b
                })
                .map(|(i, _)| i)
                .collect();
            assert_eq!(terrain.matches(bounds), expected);
            assert!(terrain.candidates(bounds).len() <= 3);
        }
        assert_eq!(
            terrain.triangles(1, vec![0., 0., 64., 4.], 1, 1).unwrap()[1],
            1.
        );
    }
}

#[cfg(test)]
mod lifetime_tests {
    use super::*;
    #[test]
    fn cached_revision_stays_readable_without_polling_the_revision_getter() {
        let mut app = App::new();
        let entity = app.world_mut().spawn(Terrain::fixture()).id();
        app.add_systems(Update, publish);
        app.update();
        let terrain = app.world().get::<Terrain>(entity).unwrap();
        assert_eq!(
            terrain
                .triangles(1, vec![0., 0., 4., 4.], 0, 512)
                .unwrap()
                .len(),
            17
        );
        assert!(terrain.requested.load(Ordering::Relaxed));
        app.update();
        app.update();
        assert!(
            app.world()
                .get::<Terrain>(entity)
                .unwrap()
                .triangles(1, vec![0., 0., 4., 4.], 0, 512)
                .is_some()
        );
    }
}
