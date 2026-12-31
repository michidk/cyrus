//! Redguard-only barrel remodeling with separate staves, recessed heads, iron hoops and rivets.
use super::{Geometry, Refined, Surface, Vertex};
use anyhow::Result;
use bevy::math::Vec3;
use std::f32::consts::{PI, TAU};

/// Upstream artistic source and MIT declaration; grants no license to Bethesda art.
pub const ATTRIBUTION: &str = include_str!("NOTICE");

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
pub(crate) fn caps(source: &Geometry) -> bool {
    if source.positions.len() > 512 {
        return false;
    }
    let low = source
        .positions
        .iter()
        .map(|point| Vec3::from_array(*point))
        .reduce(Vec3::min);
    let high = source
        .positions
        .iter()
        .map(|point| Vec3::from_array(*point))
        .reduce(Vec3::max);
    let (Some(low), Some(high)) = (low, high) else {
        return false;
    };
    let size = high - low;
    (size.y - 3.2).abs() < 0.02 && (size.x - 2.4).abs() < 0.02 && (size.z - 2.0).abs() < 0.1
}

/// Rebuild BARREL using the artistic construction in tes4skyrim's cooperage recipe.
/// Profiles, stave count, hoop locations and head dimensions follow reference commit
/// a375fc10a7448c5698a90305c2edc8c939b7c013. Noise and the wood/iron atlas are independently
/// generated here: no scans, upstream packs, Skyrim data, Python or Blender are required.
/// Unsupported source proportions are left original; units are exported GLB units.
pub fn barrel(source: &Geometry) -> Result<Option<Refined>> {
    source.validate()?;
    if source.positions.len() > 512 {
        return Ok(None);
    }
    let low = source
        .positions
        .iter()
        .map(|point| Vec3::from_array(*point))
        .reduce(Vec3::min);
    let high = source
        .positions
        .iter()
        .map(|point| Vec3::from_array(*point))
        .reduce(Vec3::max);
    let (Some(low), Some(high)) = (low, high) else {
        return Ok(None);
    };
    let size = high - low;
    if (size.y - 3.2).abs() > 0.02
        || !(2.5..=3.3).contains(&size.x)
        || !(2.5..=3.3).contains(&size.z)
    {
        return Ok(None);
    }
    let mut build = Builder {
        vertices: Vec::new(),
        uv: Vec::new(),
    };
    let profile: Vec<_> = (0..7)
        .map(|station| {
            let height = -32.0 + station as f32 * 64.0 / 6.0;
            [
                height,
                22.6 + 7.9 * (height / 32.0 * PI / 2.0).cos().max(0.0).powf(0.8),
            ]
        })
        .collect();
    for stave in 0..16 {
        let first = stave as f32 / 16.0 * TAU;
        let last = (stave + 1) as f32 / 16.0 * TAU;
        let half = (last - first) / 2.0;
        let lift = (stave as f32 * 2.399).sin() * 0.25;
        let loops: Vec<Vec<Vec3>> = profile
            .iter()
            .map(|&[height, radius]| {
                [
                    (first, radius - 0.55),
                    (first + 0.14 * half, radius + lift),
                    ((first + last) / 2.0, radius + lift + 0.012 * radius),
                    (last - 0.14 * half, radius + lift),
                    (last, radius - 0.55),
                    (last, radius - 2.4),
                    (first, radius - 2.4),
                ]
                .into_iter()
                .map(|(angle, reach)| Vec3::new(reach * angle.cos(), reach * angle.sin(), height))
                .collect()
            })
            .collect();
        build.loft(&loops, false, true);
    }
    for side in [-1.0, 1.0] {
        let height = side * 30.0;
        let radius = 21.0_f32;
        for plank in 0..4 {
            let left = (-radius + plank as f32 * radius / 2.0 + 0.35).max(-radius * 0.995);
            let right = (-radius + (plank + 1) as f32 * radius / 2.0 - 0.35).min(radius * 0.995);
            let mut outline = Vec::new();
            for index in 0..5 {
                let across = left + (right - left) * index as f32 / 4.0;
                outline.push(Vec3::new(
                    (radius * radius - across * across).max(0.0).sqrt(),
                    across,
                    height,
                ));
            }
            for index in (0..5).rev() {
                let across = left + (right - left) * index as f32 / 4.0;
                outline.push(Vec3::new(
                    -(radius * radius - across * across).max(0.0).sqrt(),
                    across,
                    height,
                ));
            }
            let second: Vec<_> = outline
                .iter()
                .map(|point| *point - Vec3::Z * side * 1.8)
                .collect();
            build.loft(&[second, outline], false, true);
        }
    }
    for middle in [-16.4, 16.4] {
        let bottom = middle - 3.2;
        let top = middle + 3.2;
        let lower = radius_at(&profile, bottom);
        let upper = radius_at(&profile, top);
        build.lathe(
            Vec3::ZERO,
            Vec3::Z,
            &[
                [bottom, lower - 0.3],
                [bottom, lower + 0.6],
                [bottom + 0.4, lower + 1.0],
                [top - 0.4, upper + 1.0],
                [top, upper + 0.6],
                [top, upper - 0.3],
            ],
            32,
        );
        let reach = radius_at(&profile, middle) + 1.0;
        for degrees in [20.0_f32, 140.0, 260.0] {
            for step in [-1.0, 1.0] {
                let angle = degrees.to_radians() + step * 2.2 / reach;
                let way = Vec3::new(angle.cos(), angle.sin(), 0.0);
                let radius = 0.11 * 6.4 + 0.35;
                build.lathe(
                    way * (reach - 0.1) + Vec3::Z * middle,
                    way,
                    &[
                        [-0.2 * radius, radius],
                        [0.35 * radius, 0.85 * radius],
                        [0.65 * radius, 0.02 * radius],
                    ],
                    6,
                );
            }
        }
    }
    let center = (low + high) / 2.0;
    for vertex in &mut build.vertices {
        let point = Vec3::from_array(vertex.position);
        let position = Vec3::new(point.x, point.z, -point.y) / 20.0 + center;
        let normal = Vec3::from_array(vertex.normal);
        vertex.position = position.to_array();
        vertex.normal = [normal.x, normal.z, -normal.y];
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
            .expect("validated barrel has source vertices");
        vertex.source = [nearest; 2];
    }
    let refined = Refined {
        vertices: build.vertices,
        hidden: false,
        surface: Some(Surface {
            dimensions: [512, 256],
            rgba: atlas(),
            uv: build.uv,
        }),
    };
    refined.validate(source.positions.len())?;
    Ok(Some(refined))
}

fn radius_at(profile: &[[f32; 2]], height: f32) -> f32 {
    let pair = profile
        .windows(2)
        .find(|pair| height <= pair[1][0])
        .expect("hoops lie within the barrel profile");
    pair[0][1] + (pair[1][1] - pair[0][1]) * (height - pair[0][0]) / (pair[1][0] - pair[0][0])
}

struct Builder {
    vertices: Vec<Vertex>,
    uv: Vec<[f32; 2]>,
}

impl Builder {
    fn triangle(&mut self, points: [Vec3; 3], uv: [[f32; 2]; 3], metal: bool) {
        let normal = (points[1] - points[0])
            .cross(points[2] - points[0])
            .normalize_or_zero();
        if normal == Vec3::ZERO {
            return;
        }
        for (point, uv) in points.into_iter().zip(uv) {
            self.vertices.push(Vertex {
                position: point.to_array(),
                normal: normal.to_array(),
                source: [0; 2],
                weight: 0.0,
            });
            self.uv.push([
                0.01 + f32::from(u8::from(metal)) * 0.5 + uv[0] * 0.48,
                0.01 + uv[1] * 0.98,
            ]);
        }
    }

    fn loft(&mut self, loops: &[Vec<Vec3>], metal: bool, caps: bool) {
        let start = self.vertices.len();
        let sides = loops[0].len();
        for station in 0..loops.len() - 1 {
            for side in 0..sides {
                let next = (side + 1) % sides;
                let points = [
                    loops[station][side],
                    loops[station + 1][side],
                    loops[station + 1][next],
                    loops[station][next],
                ];
                let first = side as f32 / sides as f32;
                let last = (side + 1) as f32 / sides as f32;
                let low = station as f32 / (loops.len() - 1) as f32;
                let high = (station + 1) as f32 / (loops.len() - 1) as f32;
                let uv = [[first, low], [first, high], [last, high], [last, low]];
                for indices in [[0, 1, 2], [0, 2, 3]] {
                    self.triangle(
                        indices.map(|index| points[index]),
                        indices.map(|index| uv[index]),
                        metal,
                    );
                }
            }
        }
        for (index, reverse) in [(0, true), (loops.len() - 1, false)]
            .into_iter()
            .filter(|_| caps)
        {
            let ring = &loops[index];
            let middle = ring.iter().copied().sum::<Vec3>() / sides as f32;
            for side in 0..sides {
                let mut points = [middle, ring[side], ring[(side + 1) % sides]];
                if reverse {
                    points.swap(1, 2);
                }
                self.triangle(
                    points,
                    points.map(|point| [point.x / 72.0 + 0.5, point.y / 72.0 + 0.5]),
                    metal,
                );
            }
        }
        let volume: f32 = self.vertices[start..]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                Vec3::from_array(triangle[0].position).dot(
                    Vec3::from_array(triangle[1].position)
                        .cross(Vec3::from_array(triangle[2].position)),
                )
            })
            .sum();
        if volume < 0.0 {
            for triangle in self.vertices[start..].as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
                for vertex in triangle {
                    vertex.normal = vertex.normal.map(|value| -value);
                }
            }
            for triangle in self.uv[start..].as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
            }
        }
    }

    fn lathe(&mut self, center: Vec3, axis: Vec3, profile: &[[f32; 2]], sides: usize) {
        let side = axis
            .cross(if axis.z.abs() < 0.9 { Vec3::Z } else { Vec3::Y })
            .normalize();
        let up = axis.cross(side);
        let loops: Vec<Vec<Vec3>> = profile
            .iter()
            .chain(profile.first())
            .map(|&[height, radius]| {
                (0..sides)
                    .map(|index| {
                        let angle = index as f32 / sides as f32 * TAU;
                        center + axis * height + radius * (side * angle.cos() + up * angle.sin())
                    })
                    .collect()
            })
            .collect();
        self.loft(&loops, true, false);
    }
}

fn atlas() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(512 * 256 * 4);
    for row in 0..256_u32 {
        for column in 0..512_u32 {
            let grain = ((column % 256) as f32 * 0.46 + (row as f32 * 0.031).sin() * 1.4).sin();
            let noise = (column.wrapping_mul(374761393) ^ row.wrapping_mul(668265263))
                .wrapping_mul(1274126177);
            let speckle = (noise >> 24) as f32 / 255.0;
            let (color, tone) = if column < 256 {
                ([86.0, 43.0, 27.0], 0.82 + 0.17 * grain + 0.16 * speckle)
            } else {
                ([86.0, 88.0, 91.0], 0.7 + 0.35 * speckle)
            };
            pixels.extend(color.map(|channel| (channel * tone).clamp(0.0, 255.0) as u8));
            pixels.push(255);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn barrel_rebuilds_parts_with_new_material_and_rejects_other_proportions() {
        let mut source = Geometry {
            positions: vec![[-1.6, -1.6, -1.4], [1.6, 1.6, 1.4], [0.0, 0.0, 0.0]],
            indices: vec![0, 1, 2],
        };
        let key = source.key().unwrap();
        let remodeled = barrel(&source).unwrap().unwrap();
        remodeled.validate(3).unwrap();
        assert!(remodeled.vertices.len() > 5_000);
        assert!(
            remodeled
                .vertices
                .iter()
                .any(|vertex| !source.positions.contains(&vertex.position))
        );
        assert_eq!(source.key().unwrap(), key);
        let surface = remodeled.surface.as_ref().unwrap();
        assert_eq!(surface.dimensions, [512, 256]);
        assert_ne!(&surface.rgba[..4], &surface.rgba[256 * 4..257 * 4]);
        assert!(
            remodeled
                .vertices
                .iter()
                .all(|vertex| (Vec3::from_array(vertex.normal).length() - 1.0).abs() < 1e-4)
        );
        let mut malformed = remodeled;
        malformed.surface.as_mut().unwrap().uv[0][0] = f32::NAN;
        assert!(malformed.validate(3).is_err());
        malformed.surface.as_mut().unwrap().uv[0][0] = 0.0;
        malformed.surface.as_mut().unwrap().rgba.pop();
        assert!(malformed.validate(3).is_err());
        source.positions[1][1] = 5.0;
        assert!(barrel(&source).unwrap().is_none());
    }
}
