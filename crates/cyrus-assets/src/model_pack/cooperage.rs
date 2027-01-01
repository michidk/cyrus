//! Mechanical conversion of pinned upstream cooperage output, without local artistic recipes.
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
use super::{Geometry, Refined, Surface, Vertex};
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
use anyhow::{Context, Result, ensure};
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
use bevy::math::Vec3;

/// Attribution and MIT permission for the upstream source executed by the bridge.
pub const ATTRIBUTION: &str = include_str!("NOTICE");
/// Source revision used for recipes, materials, baked occlusion and simplification.
pub const REVISION: &str = "a375fc10a7448c5698a90305c2edc8c939b7c013";

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
#[derive(serde::Deserialize)]
pub(crate) struct UpstreamModel {
    revision: String,
    materials: std::collections::BTreeMap<String, Material>,
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
#[derive(serde::Deserialize)]
struct Material {
    rows: Vec<[f32; 11]>,
    dimensions: [u32; 2],
    #[serde(with = "super::pixels")]
    color: Vec<u8>,
    #[serde(with = "super::pixels")]
    normal: Vec<u8>,
    #[serde(default)]
    look: Look,
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
#[derive(Default, serde::Deserialize)]
struct Look {
    #[serde(default)]
    both_sides: bool,
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
impl UpstreamModel {
    pub(crate) fn read(folder: &std::path::Path, model: &str) -> Result<Self> {
        ensure!(
            model
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_#".contains(&byte)),
            "invalid upstream model name"
        );
        let file = folder.join(format!("{model}.json"));
        ensure!(
            file.metadata()?.len() <= 512 * 1024 * 1024,
            "{}: upstream output exceeds budget",
            file.display()
        );
        let result: Self = serde_json::from_slice(&std::fs::read(&file)?)
            .with_context(|| format!("{}: upstream cooperage output", file.display()))?;
        ensure!(
            result.revision == REVISION
                && !result.materials.is_empty()
                && result.materials.len() <= 64,
            "{}: not a pinned upstream model recipe",
            file.display()
        );
        Ok(result)
    }

    pub(crate) fn materials(&self) -> Vec<&str> {
        self.materials.keys().map(String::as_str).collect()
    }

    pub(crate) fn convert(&self, source: &Geometry, key: &str) -> Result<Refined> {
        source.validate()?;
        ensure!(
            !source.positions.is_empty(),
            "upstream model: source primitive is empty"
        );
        let material = self
            .materials
            .get(key)
            .with_context(|| format!("missing upstream material {key}"))?;
        let mut chunks = material.rows.chunks(60_000);
        let mut result = self.convert_rows(
            source,
            material,
            chunks.next().context("empty upstream material")?,
        )?;
        for rows in chunks {
            result
                .parts
                .push(self.convert_rows(source, material, rows)?);
        }
        result.validate(source.positions.len())?;
        Ok(result)
    }

    fn convert_rows(
        &self,
        source: &Geometry,
        material: &Material,
        rows: &[[f32; 11]],
    ) -> Result<Refined> {
        let vertices = rows
            .iter()
            .map(|row| {
                let position = Vec3::new(-row[0], row[2], row[1]) / 20.0;
                let nearest = source
                    .positions
                    .iter()
                    .enumerate()
                    .min_by(|(_, first), (_, second)| {
                        position
                            .distance_squared(Vec3::from_array(**first))
                            .total_cmp(&position.distance_squared(Vec3::from_array(**second)))
                    })
                    .map(|(index, _)| index as u32)
                    .expect("nonempty source was validated");
                Vertex {
                    position: position.to_array(),
                    normal: [-row[3], row[5], row[4]],
                    source: [nearest; 2],
                    weight: 0.0,
                }
            })
            .collect();
        let refined = Refined {
            parts: Vec::new(),
            vertices,
            hidden: false,
            surface: Some(Surface {
                dimensions: material.dimensions,
                rgba: material.color.clone(),
                normal_rgba: material.normal.clone(),
                both_sides: material.look.both_sides,
                uv: rows.iter().map(|row| [row[6], row[7]]).collect(),
                tint: rows.iter().map(|row| [row[8], row[9], row[10]]).collect(),
            }),
        };
        refined.validate(source.positions.len())?;
        Ok(refined)
    }
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
pub(crate) fn source_part(source: &Geometry, iron: bool) -> bool {
    if source.positions.len() > 512 || source.positions.is_empty() {
        return false;
    }
    let low = source
        .positions
        .iter()
        .map(|point| Vec3::from_array(*point))
        .reduce(Vec3::min)
        .expect("source is nonempty");
    let high = source
        .positions
        .iter()
        .map(|point| Vec3::from_array(*point))
        .reduce(Vec3::max)
        .expect("source is nonempty");
    let size = high - low;
    let supported = if iron {
        (size.x - 2.4).abs() < 0.02 && (size.z - 2.0).abs() < 0.1
    } else {
        (2.5..=3.3).contains(&size.x) && (2.5..=3.3).contains(&size.z)
    };
    (size.y - 3.2).abs() < 0.02 && supported
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "native")]
    #[test]
    fn large_material_chunks_keep_their_own_rows() {
        use super::*;
        let mut rows = vec![[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]; 60_003];
        rows[60_000][0] = 20.0;
        let upstream: UpstreamModel = serde_json::from_value(serde_json::json!({
            "revision": REVISION,
            "materials": {"wood": {"rows": rows, "dimensions": [1,1], "color": [80,40,20,255], "normal": [128,128,255,37]}}
        })).unwrap();
        let source = Geometry {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
        };
        let result = upstream.convert(&source, "wood").unwrap();
        assert_eq!(result.vertices.len(), 60_000);
        assert_eq!(result.parts.len(), 1);
        assert_eq!(result.parts[0].vertices.len(), 3);
        assert_eq!(result.parts[0].vertices[0].position, [-1.0, 0.0, 0.0]);
        assert!(result.parts[0].parts.is_empty());
    }

    #[cfg(feature = "native")]
    #[test]
    fn mechanical_export_preserves_rows_maps_and_baked_tint() {
        use super::*;
        let rows = vec![[20.0, 40.0, 60.0, 0.0, 0.0, 1.0, -0.25, 2.0, 0.5, 0.6, 0.7]; 3];
        let material = serde_json::json!({
            "rows": rows,
            "dimensions": [1,1], "color": [80,40,20,255], "normal": [128,128,255,37]
        });
        let upstream: UpstreamModel = serde_json::from_value(serde_json::json!({
            "revision": REVISION, "materials": {"red oak": material.clone(), "iron": material}
        }))
        .unwrap();
        let source = Geometry {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
        };
        let result = upstream.convert(&source, "red oak").unwrap();
        assert_eq!(result.vertices[0].position, [-1.0, 3.0, 2.0]);
        assert_eq!(result.vertices[0].normal, [0.0, 1.0, 0.0]);
        let surface = result.surface.unwrap();
        assert_eq!(surface.uv, vec![[-0.25, 2.0]; 3]);
        assert_eq!(surface.tint, vec![[0.5, 0.6, 0.7]; 3]);
        assert_eq!(surface.rgba, [80, 40, 20, 255]);
        assert_eq!(surface.normal_rgba, [128, 128, 255, 37]);
    }

    #[cfg(feature = "native")]
    #[test]
    fn upstream_axes_match_original_scene_axes_without_reversing_winding() {
        use super::*;
        let original = [[20.0, 40.0, 60.0], [40.0, 60.0, 60.0], [20.0, 60.0, 80.0]];
        let original_normal = Vec3::new(1.0, -1.0, 1.0).normalize();
        let rows: Vec<_> = original
            .iter()
            .map(|[original_x, original_y, original_z]| {
                [
                    *original_x,
                    *original_z,
                    -*original_y,
                    original_normal.x,
                    original_normal.z,
                    -original_normal.y,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    1.0,
                ]
            })
            .collect();
        let upstream: UpstreamModel = serde_json::from_value(serde_json::json!({
            "revision": REVISION,
            "materials": {"pump": {"rows": rows, "dimensions": [1,1],
                "color": [80,40,20,255], "normal": [128,128,255,37]}}
        }))
        .unwrap();
        let source = Geometry {
            positions: original
                .iter()
                .map(|[original_x, original_y, original_z]| {
                    [-original_x / 20.0, -original_y / 20.0, original_z / 20.0]
                })
                .collect(),
            indices: vec![0, 1, 2],
        };
        let result = upstream.convert(&source, "pump").unwrap();
        let expected_normal = Vec3::new(-original_normal.x, -original_normal.y, original_normal.z);
        for (index, vertex) in result.vertices.iter().enumerate() {
            assert_eq!(vertex.position, source.positions[index]);
            assert_eq!(vertex.source, [index as u32; 2]);
            assert_eq!(vertex.normal, expected_normal.to_array());
        }
        let points: Vec<_> = result
            .vertices
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position))
            .collect();
        let face_normal = (points[1] - points[0])
            .cross(points[2] - points[0])
            .normalize();
        assert!(face_normal.dot(expected_normal) > 0.999);
    }
}
