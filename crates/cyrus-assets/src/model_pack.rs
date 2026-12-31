//! Opt-in render geometry, independent of graphics fidelity and logical model topology.
use anyhow::{Result, ensure};
use bevy::math::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod cooperage;
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
pub mod native;

/// Local asset-pack selection. Original is also the fallback for unsupported meshes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    #[default]
    Original,
    Reworked,
}

/// Triangle geometry in exported GLB units; normals and other attributes remain renderer-owned.
#[derive(Serialize, Deserialize)]
pub struct Geometry {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// A generated vertex interpolates attributes between two original primitive vertices.
#[derive(Serialize, Deserialize)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub source: [u32; 2],
    pub weight: f32,
}

/// A source primitive's replacement triangles, or suppression beneath its group's complete remodel.
/// Never replaces collision or frame records; hidden primitives have no generated data.
#[derive(Serialize, Deserialize)]
pub struct Refined {
    pub vertices: Vec<Vertex>,
    #[serde(default)]
    pub surface: Option<Surface>,
    #[serde(default)]
    pub hidden: bool,
}

/// A locally generated RGBA8 sRGB atlas and independent normalized UVs, not an installed texture.
#[derive(Serialize, Deserialize)]
pub struct Surface {
    pub dimensions: [u32; 2],
    pub rgba: Vec<u8>,
    pub uv: Vec<[f32; 2]>,
}

impl Geometry {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.positions.len() <= 60_000,
            "model pack: primitive exceeds vertex budget"
        );
        ensure!(
            self.indices.len() <= 15_000 && self.indices.len().is_multiple_of(3),
            "model pack: primitive exceeds triangle budget or has incomplete triangles"
        );
        ensure!(
            self.positions
                .iter()
                .flatten()
                .all(|value| value.is_finite()),
            "model pack: nonfinite source position"
        );
        ensure!(
            self.indices
                .iter()
                .all(|&index| (index as usize) < self.positions.len()),
            "model pack: source index outside primitive"
        );
        Ok(())
    }

    /// Content identity includes topology and exact positions, not installation paths or timestamps.
    pub fn key(&self) -> Result<String> {
        self.validate()?;
        let mut hash = blake3::Hasher::new();
        hash.update(b"cyrus-static-refinement-v1");
        hash.update(&(self.positions.len() as u64).to_le_bytes());
        for value in self.positions.iter().flatten() {
            hash.update(&value.to_bits().to_le_bytes());
        }
        for index in &self.indices {
            hash.update(&index.to_le_bytes());
        }
        Ok(hash.finalize().to_hex().to_string())
    }

    /// Bind an artifact to both the named source model and its exact original geometry.
    pub fn model_key(&self, model: &str) -> Result<String> {
        Ok(
            blake3::hash(format!("cyrus-remodel-v2:{model}:{}", self.key()?).as_bytes())
                .to_hex()
                .to_string(),
        )
    }

    /// One subdivision with tangent-plane rounding, following tes4skyrim's `Shell.rounded`.
    /// The upstream 40-degree crease and 0.75 pull are artistic settings, not original engine rules.
    /// Exact shared positions are welded for adjacency only; open and sharp edges stay fixed.
    pub fn refine(&self) -> Result<Option<Refined>> {
        self.validate()?;
        let mut welded = BTreeMap::new();
        let mut points = Vec::new();
        let owners: Vec<usize> = self
            .positions
            .iter()
            .map(|position| {
                let key = position.map(|value| if value == 0.0 { 0 } else { value.to_bits() });
                *welded.entry(key).or_insert_with(|| {
                    points.push(Vec3::from_array(*position));
                    points.len() - 1
                })
            })
            .collect();
        let triangles = self.indices.as_chunks::<3>().0.to_vec();
        let mut incident = vec![Vec::new(); points.len()];
        let mut edges: BTreeMap<[usize; 2], Vec<usize>> = BTreeMap::new();
        let mut crosses = Vec::new();
        for (face, triangle) in triangles.iter().enumerate() {
            let corners = triangle.map(|index| owners[index as usize]);
            let cross = (points[corners[1]] - points[corners[0]])
                .cross(points[corners[2]] - points[corners[0]]);
            crosses.push(cross);
            if cross.length_squared() <= f32::EPSILON {
                continue;
            }
            for corner in corners {
                incident[corner].push(face);
            }
            for mut edge in [
                [corners[0], corners[1]],
                [corners[1], corners[2]],
                [corners[2], corners[0]],
            ] {
                edge.sort();
                edges.entry(edge).or_default().push(face);
            }
        }
        let normals: Vec<_> = crosses
            .iter()
            .map(|cross| cross.normalize_or_zero())
            .collect();
        let crease = 40_f32.to_radians().cos();
        let corner_normal = |point: usize, reference: Vec3| {
            incident[point]
                .iter()
                .filter(|&&face| normals[face].dot(reference) > crease)
                .fold(Vec3::ZERO, |sum, &face| sum + crosses[face])
                .normalize_or_zero()
        };
        let mut vertices = Vec::with_capacity(triangles.len() * 12);
        let mut changed = false;
        for (face, triangle) in triangles.iter().enumerate() {
            let source = triangle.map(|index| owners[index as usize]);
            let corners = source.map(|point| points[point]);
            let shading = source.map(|point| corner_normal(point, normals[face]));
            let mut middle = [Vec3::ZERO; 3];
            let mut middle_normal = [Vec3::ZERO; 3];
            for (edge_index, [first, second]) in [[0, 1], [1, 2], [2, 0]].into_iter().enumerate() {
                let center = (corners[first] + corners[second]) * 0.5;
                let mut edge = [source[first], source[second]];
                edge.sort();
                let sides = edges.get(&edge).map(Vec::as_slice).unwrap_or_default();
                let mut target = center;
                if let [left, right] = sides
                    && normals[*left].dot(normals[*right]) > crease
                {
                    let reference = (normals[*left] + normals[*right]).normalize_or_zero();
                    let first_normal = corner_normal(source[first], reference);
                    let second_normal = corner_normal(source[second], reference);
                    let first_plane =
                        center - first_normal * (center - corners[first]).dot(first_normal);
                    let second_plane =
                        center - second_normal * (center - corners[second]).dot(second_normal);
                    target += ((first_plane + second_plane) * 0.5 - center) * 0.75;
                }
                changed |= target.distance_squared(center) > 1e-10;
                middle[edge_index] = target;
                middle_normal[edge_index] = (shading[first] + shading[second]).normalize_or_zero();
            }
            let samples = [
                (corners[0], shading[0], [triangle[0], triangle[0]], 0.0),
                (corners[1], shading[1], [triangle[1], triangle[1]], 0.0),
                (corners[2], shading[2], [triangle[2], triangle[2]], 0.0),
                (middle[0], middle_normal[0], [triangle[0], triangle[1]], 0.5),
                (middle[1], middle_normal[1], [triangle[1], triangle[2]], 0.5),
                (middle[2], middle_normal[2], [triangle[2], triangle[0]], 0.5),
            ];
            for index in [0, 3, 5, 3, 1, 4, 5, 4, 2, 3, 4, 5] {
                let (position, normal, source, weight) = samples[index];
                vertices.push(Vertex {
                    position: position.to_array(),
                    normal: normal.to_array(),
                    source,
                    weight,
                });
            }
        }
        Ok(changed.then_some(Refined {
            vertices,
            surface: None,
            hidden: false,
        }))
    }
}

impl Refined {
    /// Validate generated records before interpolation or allocation by the renderer.
    pub fn validate(&self, source_vertices: usize) -> Result<()> {
        if self.hidden {
            ensure!(
                self.vertices.is_empty() && self.surface.is_none(),
                "model pack: hidden source primitive must carry no replacement geometry or material"
            );
            return Ok(());
        }
        ensure!(
            !self.vertices.is_empty()
                && self.vertices.len() <= 60_000
                && self.vertices.len().is_multiple_of(3),
            "model pack: invalid generated triangle count"
        );
        ensure!(
            self.vertices.iter().all(|vertex| {
                vertex
                    .position
                    .iter()
                    .chain(&vertex.normal)
                    .all(|value| value.is_finite())
                    && vertex
                        .source
                        .iter()
                        .all(|&index| (index as usize) < source_vertices)
                    && vertex.weight.is_finite()
                    && (0.0..=1.0).contains(&vertex.weight)
            }),
            "model pack: invalid generated vertex or attribute mapping"
        );
        if let Some(surface) = &self.surface {
            let [width, height] = surface.dimensions;
            ensure!(
                (1..=512).contains(&width)
                    && (1..=512).contains(&height)
                    && surface.rgba.len() == width as usize * height as usize * 4
                    && surface.uv.len() == self.vertices.len()
                    && surface
                        .uv
                        .iter()
                        .flatten()
                        .all(|value| value.is_finite() && (0.0..=1.0).contains(value)),
                "model pack: invalid generated atlas or UVs"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curved() -> Geometry {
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
    fn curvature_generates_finite_triangles_without_mutating_source() {
        let source = curved();
        let before = source.key().unwrap();
        let refined = source.refine().unwrap().unwrap();
        refined.validate(source.positions.len()).unwrap();
        assert_eq!(refined.vertices.len(), source.indices.len() * 4);
        assert_eq!(source.key().unwrap(), before);
        let repeat = source.refine().unwrap().unwrap();
        assert_eq!(
            serde_json::to_vec(&refined).unwrap(),
            serde_json::to_vec(&repeat).unwrap()
        );
        assert!(refined.vertices.iter().any(|vertex| {
            let [first, second] = vertex
                .source
                .map(|index| Vec3::from_array(source.positions[index as usize]));
            Vec3::from_array(vertex.position).distance(first.lerp(second, vertex.weight)) > 1e-5
        }));
    }

    #[test]
    fn planar_open_edges_do_not_invent_detail() {
        let source = Geometry {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            indices: vec![0, 1, 2],
        };
        assert!(source.refine().unwrap().is_none());
    }

    #[test]
    fn invalid_source_and_generated_mapping_are_rejected() {
        let mut source = curved();
        source.indices[0] = 100;
        assert!(source.refine().is_err());
        source.indices[0] = 0;
        let mut refined = source.refine().unwrap().unwrap();
        refined.vertices[0].weight = f32::NAN;
        assert!(refined.validate(source.positions.len()).is_err());
    }
}
