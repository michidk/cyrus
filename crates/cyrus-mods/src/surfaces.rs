//! Bounded read-only static floor queries for mod-owned surface geometry.
use bevy::prelude::*;
use cyrus_script::{
    player::data::{PlayerScene, PlayerSceneRequest},
    script::ScriptActors,
};
use std::collections::{BTreeMap, BTreeSet};

const CELL: f32 = 32.0;
const TRIANGLES: usize = 1_000_000;
const REFERENCES: usize = 4_000_000;

#[derive(Default)]
pub(crate) struct Floors {
    world: Option<(u32, u64)>,
    requested: bool,
    snapshot: Option<Snapshot>,
    failed: bool,
    owners: BTreeMap<String, usize>,
    total: usize,
    users: BTreeSet<String>,
}

#[derive(Default)]
struct Snapshot {
    triangles: Vec<[Vec3; 3]>,
    cells: BTreeMap<(i32, i32), Vec<usize>>,
    references: usize,
}

fn cell(value: f32) -> i32 {
    (value / CELL).floor() as i32
}

impl Snapshot {
    fn insert(&mut self, triangle: [Vec3; 3]) -> anyhow::Result<()> {
        anyhow::ensure!(
            triangle.iter().all(|point| point.is_finite()),
            "nonfinite static surface"
        );
        let normal = (triangle[1] - triangle[0]).cross(triangle[2] - triangle[0]);
        if normal.y.abs() < normal.length() * 0.2 || normal.length_squared() < 1e-10 {
            return Ok(());
        }
        let low = triangle
            .iter()
            .fold(Vec3::MAX, |bound, point| bound.min(*point));
        let high = triangle
            .iter()
            .fold(Vec3::MIN, |bound, point| bound.max(*point));
        let count = (i64::from(cell(high.x)) - i64::from(cell(low.x)) + 1)
            .checked_mul(i64::from(cell(high.z)) - i64::from(cell(low.z)) + 1)
            .and_then(|value| usize::try_from(value).ok());
        anyhow::ensure!(
            self.triangles.len() < TRIANGLES
                && count.is_some_and(|count| count <= REFERENCES - self.references),
            "static surface budget exhausted"
        );
        let index = self.triangles.len();
        self.triangles.push(triangle);
        for column in cell(low.x)..=cell(high.x) {
            for row in cell(low.z)..=cell(high.z) {
                self.cells.entry((column, row)).or_default().push(index);
                self.references += 1;
            }
        }
        Ok(())
    }

    fn hit(&self, origin: Vec3, depth: f32) -> Vec<f32> {
        self.cells
            .get(&(cell(origin.x), cell(origin.z)))
            .into_iter()
            .flatten()
            .filter_map(|index| {
                let triangle = self.triangles[*index];
                let edge = triangle[1] - triangle[0];
                let other = triangle[2] - triangle[0];
                let normal = edge.cross(other).normalize();
                let height = triangle[0].y
                    - (normal.x * (origin.x - triangle[0].x)
                        + normal.z * (origin.z - triangle[0].z))
                        / normal.y;
                if height > origin.y || origin.y - height > depth {
                    return None;
                }
                let point = Vec3::new(origin.x, height, origin.z);
                if (0..3).any(|corner| {
                    (triangle[(corner + 1) % 3] - triangle[corner])
                        .cross(point - triangle[corner])
                        .dot(normal)
                        < -0.0001
                }) {
                    return None;
                }
                Some((
                    height,
                    point,
                    if normal.y < 0.0 { -normal } else { normal },
                    triangle,
                ))
            })
            .max_by(|left, right| left.0.total_cmp(&right.0))
            .map(|(_, point, normal, triangle)| {
                point
                    .to_array()
                    .into_iter()
                    .chain(normal.to_array())
                    .chain(triangle.into_iter().flat_map(|point| point.to_array()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn build(scene: &PlayerScene) -> anyhow::Result<Self> {
        let mut snapshot = Self::default();
        let convert = |point: Vec3| {
            Vec3::new(
                -point.x / 20.0,
                -point.y / 20.0,
                (point.z - 65_535.996) / 20.0,
            )
        };
        for placement in &scene.collision.placements {
            let model = scene
                .collision
                .models
                .get(&placement.model)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "world {} surface model {} missing",
                        scene.world,
                        placement.model
                    )
                })?;
            let rotation = Mat3::from_cols_array(
                &placement.rotation.map(|value| value as f32 / 268_435_456.0),
            )
            .transpose();
            for face in &model.geometry.faces {
                for corner in 1..face.len().saturating_sub(1) {
                    let mut triangle = [Vec3::ZERO; 3];
                    for (target, index) in
                        triangle
                            .iter_mut()
                            .zip([face[0], face[corner], face[corner + 1]])
                    {
                        let point = model.geometry.vertices.get(index).ok_or_else(|| {
                            anyhow::anyhow!(
                                "world {} model {} invalid surface vertex {index}",
                                scene.world,
                                placement.model
                            )
                        })?;
                        *target = convert(
                            rotation * Vec3::from_array(*point)
                                + Vec3::from_array(placement.position.map(|value| value as f32)),
                        );
                    }
                    snapshot.insert(triangle)?;
                }
            }
        }
        if let Some(terrain) = &scene.terrain {
            for row in 2..255_i64 {
                for column in 0..255_i64 {
                    let corners = [
                        (column, row),
                        (column + 1, row),
                        (column + 1, row - 1),
                        (column, row - 1),
                    ];
                    let points = corners.map(|(column, row)| {
                        terrain
                            .sample_dry([column * 256 * 256, 0, row * 256 * 256])
                            .map(|support| {
                                convert(Vec3::new(
                                    column as f32 * 256.0,
                                    support.height as f32,
                                    row as f32 * 256.0,
                                ))
                            })
                    });
                    if let [Some(first), Some(second), Some(third), Some(fourth)] = points {
                        snapshot.insert([first, second, third])?;
                        snapshot.insert([first, third, fourth])?;
                    }
                }
            }
        }
        Ok(snapshot)
    }
}

impl Floors {
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        let mut snapshot = Snapshot::default();
        snapshot
            .insert([
                Vec3::new(-8.0, 0.0, -8.0),
                Vec3::new(-8.0, 0.0, 8.0),
                Vec3::new(8.0, 0.0, -8.0),
            ])
            .unwrap();
        snapshot
            .insert([
                Vec3::new(8.0, 0.0, 8.0),
                Vec3::new(8.0, 0.0, -8.0),
                Vec3::new(-8.0, 0.0, 8.0),
            ])
            .unwrap();
        Self {
            snapshot: Some(snapshot),
            ..default()
        }
    }
    pub(crate) fn query(
        &mut self,
        owner: &str,
        origins: &[f32],
        depth: f32,
    ) -> Option<Vec<Vec<f32>>> {
        self.requested = true;
        self.users.insert(owner.to_owned());
        let count = origins.len() / 3;
        if count == 0
            || !origins.len().is_multiple_of(3)
            || count > 128
            || self.total + count > 512
            || self.owners.get(owner).copied().unwrap_or_default() + count > 128
            || origins
                .iter()
                .any(|value| !value.is_finite() || value.abs() > 1e6)
            || !depth.is_finite()
            || !(0.0..=64.0).contains(&depth)
            || depth == 0.0
        {
            return None;
        }
        self.total += count;
        *self.owners.entry(owner.to_owned()).or_default() += count;
        let snapshot = self.snapshot.as_ref()?;
        if origins.as_chunks::<3>().0.iter().any(|point| {
            snapshot
                .cells
                .get(&(cell(point[0]), cell(point[2])))
                .is_some_and(|indices| indices.len() > 8192)
        }) {
            return None;
        }
        Some(
            origins
                .as_chunks::<3>()
                .0
                .iter()
                .map(|point| snapshot.hit(Vec3::from_array(*point), depth))
                .collect(),
        )
    }
}

pub(crate) fn publish(
    mut host: Query<&mut crate::geometry::Geometry>,
    actors: Option<Res<ScriptActors>>,
    scenes: Option<Res<Assets<PlayerScene>>>,
    request: Option<Res<PlayerSceneRequest>>,
) {
    let Ok(mut host) = host.single_mut() else {
        return;
    };
    let active = host.floor_owners();
    let floors = &mut host.floors;
    let world = actors
        .as_deref()
        .and_then(|actors| actors.current.as_ref())
        .map(|world| (world.world, world.generation()));
    if world != floors.world {
        *floors = Floors { world, ..default() };
    }
    floors.owners.clear();
    floors.total = 0;
    floors.users.retain(|owner| active.contains(owner));
    if floors.users.is_empty() {
        floors.snapshot = None;
        floors.requested = false;
        floors.failed = false;
    }
    if !floors.requested || floors.snapshot.is_some() || floors.failed {
        return;
    }
    let Some(scene) = request
        .as_deref()
        .and_then(|request| scenes.as_deref()?.get(&request.0))
        .filter(|scene| Some(scene.world) == world.map(|world| world.0))
    else {
        return;
    };
    match Snapshot::build(scene) {
        Ok(snapshot) => floors.snapshot = Some(snapshot),
        Err(error) => {
            floors.failed = true;
            error!("mod surfaces world {}: {error:#}", scene.world);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearest_surface_is_below_origin_and_bounded_by_real_triangle() {
        let mut snapshot = Snapshot::default();
        for height in [-2.0, 0.0, 4.0] {
            snapshot
                .insert([
                    Vec3::new(-1.0, height, -1.0),
                    Vec3::new(0.0, height, 1.0),
                    Vec3::new(1.0, height, -1.0),
                ])
                .unwrap();
        }
        let hit = snapshot.hit(Vec3::new(0.0, 1.0, 0.0), 8.0);
        assert_eq!(&hit[..6], &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        assert!(snapshot.hit(Vec3::new(0.9, 1.0, 0.9), 8.0).is_empty());
        assert!(snapshot.hit(Vec3::new(0.0, 3.0, 0.0), 1.0).is_empty());
    }
    #[test]
    fn floor_queries_reject_invalid_and_excessive_batches() {
        let mut floors = Floors {
            snapshot: Some(Snapshot::default()),
            ..default()
        };
        assert!(floors.query("blood", &[f32::NAN, 1.0, 0.0], 4.0).is_none());
        assert!(floors.query("blood", &[0.0; 385], 4.0).is_none());
        assert_eq!(floors.query("blood", &[0.0; 384], 4.0).unwrap().len(), 128);
        assert!(floors.query("blood", &[0.0; 3], 4.0).is_none());
        assert!(floors.query("other", &[0.0; 3], 4.0).is_some());
    }
}
