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
pub(crate) struct UpstreamBarrel {
    revision: String,
    materials: std::collections::BTreeMap<String, Material>,
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
#[derive(serde::Deserialize)]
struct Material {
    rows: Vec<[f32; 11]>,
    dimensions: [u32; 2],
    color: Vec<u8>,
    normal: Vec<u8>,
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
impl UpstreamBarrel {
    pub(crate) fn read(folder: &std::path::Path) -> Result<Self> {
        let file = folder.join("barrel.json");
        ensure!(
            file.metadata()?.len() <= 96 * 1024 * 1024,
            "{}: upstream output exceeds budget",
            file.display()
        );
        let result: Self = serde_json::from_slice(&std::fs::read(&file)?)
            .with_context(|| format!("{}: upstream cooperage output", file.display()))?;
        ensure!(
            result.revision == REVISION
                && result.materials.len() == 2
                && result.materials.contains_key("red oak")
                && result.materials.contains_key("iron"),
            "{}: not the pinned upstream barrel recipe",
            file.display()
        );
        Ok(result)
    }

    pub(crate) fn convert(&self, source: &Geometry, iron: bool) -> Result<Refined> {
        source.validate()?;
        ensure!(
            !source.positions.is_empty(),
            "BARREL: source primitive is empty"
        );
        let material = &self.materials[if iron { "iron" } else { "red oak" }];
        let vertices = material
            .rows
            .iter()
            .map(|row| {
                let position = Vec3::new(row[0], row[2], -row[1]) / 20.0;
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
                    normal: [row[3], row[5], -row[4]],
                    source: [nearest; 2],
                    weight: 0.0,
                }
            })
            .collect();
        let refined = Refined {
            vertices,
            hidden: false,
            surface: Some(Surface {
                dimensions: material.dimensions,
                rgba: material.color.clone(),
                normal_rgba: material.normal.clone(),
                uv: material.rows.iter().map(|row| [row[6], row[7]]).collect(),
                tint: material
                    .rows
                    .iter()
                    .map(|row| [row[8], row[9], row[10]])
                    .collect(),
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
    fn mechanical_export_preserves_rows_maps_and_baked_tint() {
        use super::*;
        let rows = vec![[20.0, 40.0, 60.0, 0.0, 0.0, 1.0, -0.25, 2.0, 0.5, 0.6, 0.7]; 3];
        let material = serde_json::json!({
            "rows": rows,
            "dimensions": [1,1], "color": [80,40,20,255], "normal": [128,128,255,37]
        });
        let upstream: UpstreamBarrel = serde_json::from_value(serde_json::json!({
            "revision": REVISION, "materials": {"red oak": material.clone(), "iron": material}
        }))
        .unwrap();
        let source = Geometry {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
        };
        let result = upstream.convert(&source, false).unwrap();
        assert_eq!(result.vertices[0].position, [1.0, 3.0, -2.0]);
        assert_eq!(result.vertices[0].normal, [0.0, 1.0, 0.0]);
        let surface = result.surface.unwrap();
        assert_eq!(surface.uv, vec![[-0.25, 2.0]; 3]);
        assert_eq!(surface.tint, vec![[0.5, 0.6, 0.7]; 3]);
        assert_eq!(surface.rgba, [80, 40, 20, 255]);
        assert_eq!(surface.normal_rgba, [128, 128, 255, 37]);
    }
}
