//! Opt-in render geometry, independent of graphics fidelity and logical model topology.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub mod cooperage;
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
pub mod native;
mod pixels;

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
    /// Independent upstream material parts using this same source primitive's attribute mapping.
    /// Only the outer record may own parts; each part is a complete visible triangle mesh.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Refined>,
}

/// Upstream material pixels and repeating UVs. Colour is RGBA8 sRGB; normals are
/// RGBA8 linear, DirectX green-down, with unchanged gloss in alpha. Tint includes
/// the upstream per-corner variation and baked occlusion, each channel in 0..=1.
#[derive(Clone, Serialize, Deserialize)]
pub struct Surface {
    #[serde(default)]
    pub both_sides: bool,
    pub dimensions: [u32; 2],
    #[serde(with = "pixels")]
    pub rgba: Vec<u8>,
    pub uv: Vec<[f32; 2]>,
    #[serde(default, with = "pixels")]
    pub normal_rgba: Vec<u8>,
    #[serde(default)]
    pub tint: Vec<[f32; 3]>,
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
            blake3::hash(format!("cyrus-remodel-v5:{model}:{}", self.key()?).as_bytes())
                .to_hex()
                .to_string(),
        )
    }
}

impl Refined {
    /// Validate generated records before interpolation or allocation by the renderer.
    pub fn validate(&self, source_vertices: usize) -> Result<()> {
        ensure!(
            self.parts.len() <= 63,
            "model pack: too many material parts"
        );
        for part in &self.parts {
            ensure!(
                !part.hidden && part.parts.is_empty(),
                "model pack: nested or hidden material part"
            );
            part.validate(source_vertices)?;
        }
        if self.hidden {
            ensure!(
                self.vertices.is_empty() && self.surface.is_none() && self.parts.is_empty(),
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
                (1..=4096).contains(&width)
                    && (1..=4096).contains(&height)
                    && surface.rgba.len() == width as usize * height as usize * 4
                    && (surface.normal_rgba.is_empty()
                        || surface.normal_rgba.len() == surface.rgba.len())
                    && (surface.tint.is_empty()
                        || (surface.tint.len() == self.vertices.len()
                            && surface
                                .tint
                                .iter()
                                .flatten()
                                .all(|value| value.is_finite() && (0.0..=1.0).contains(value))))
                    && surface.uv.len() == self.vertices.len()
                    && surface
                        .uv
                        .iter()
                        .flatten()
                        .all(|value| value.is_finite() && value.abs() <= 65536.0),
                "model pack: invalid generated atlas or UVs"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_identity_is_named_and_geometry_checked() {
        let mut source = Geometry {
            positions: vec![[0.0; 3]; 3],
            indices: vec![0, 1, 2],
        };
        let before = source.key().unwrap();
        assert_ne!(
            source.model_key("barrel").unwrap(),
            source.model_key("mkcrate1").unwrap()
        );
        source.positions[0][0] = 0.1;
        assert_ne!(before, source.key().unwrap());
        source.indices[0] = 100;
        assert!(source.validate().is_err());
    }

    #[test]
    fn invalid_mapping_maps_and_tints_are_rejected() {
        let mut refined = Refined {
            parts: Vec::new(),
            vertices: (0..3)
                .map(|index| Vertex {
                    position: [0.0; 3],
                    normal: [0.0, 1.0, 0.0],
                    source: [index; 2],
                    weight: 0.0,
                })
                .collect(),
            hidden: false,
            surface: Some(Surface {
                both_sides: false,
                dimensions: [1, 1],
                rgba: vec![255; 4],
                normal_rgba: vec![128, 128, 255, 37],
                uv: vec![[-2.0, 4.0]; 3],
                tint: vec![[0.5; 3]; 3],
            }),
        };
        refined.validate(3).unwrap();
        refined.vertices[0].weight = f32::NAN;
        assert!(refined.validate(3).is_err());
        refined.vertices[0].weight = 0.0;
        refined.surface.as_mut().unwrap().normal_rgba.pop();
        assert!(refined.validate(3).is_err());
        refined.surface.as_mut().unwrap().normal_rgba.push(37);
        refined.surface.as_mut().unwrap().tint[0][0] = f32::NAN;
        assert!(refined.validate(3).is_err());
        let surface = refined.surface.as_mut().unwrap();
        surface.tint[0][0] = 0.5;
        surface.dimensions = [4096, 1];
        surface.rgba = vec![255; 4096 * 4];
        surface.normal_rgba = vec![128; 4096 * 4];
        refined.validate(3).unwrap();
        refined.surface.as_mut().unwrap().dimensions[0] = 4097;
        assert!(refined.validate(3).is_err());
    }
}
