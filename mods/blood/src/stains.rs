//! Bounded temporary blood meshes, clipped to real static supporting triangles.
use cyrus_mod_sdk::{Cx, DamageEvent, Floor, Material, Mesh, Persist, StateKey, Vec3, Vertex};

const LIMIT: usize = 64;
const STATE: StateKey<Stains> = StateKey::world("stains", 1);

#[derive(Clone, Copy)]
struct Pending {
    position: Vec3,
    radius: f32,
    seed: f32,
    remaining: f32,
}
struct Stains {
    cursor: usize,
    seed: u16,
    times: [f32; LIMIT],
    pending: Vec<Pending>,
}
impl Default for Stains {
    fn default() -> Self {
        Self {
            cursor: 0,
            seed: 0,
            times: [0.0; LIMIT],
            pending: Vec::new(),
        }
    }
}
impl Persist for Stains {
    fn pack(&self) -> Vec<f32> {
        [self.cursor as f32, f32::from(self.seed)]
            .into_iter()
            .chain(self.times)
            .chain(self.pending.iter().flat_map(|pending| {
                [
                    pending.position.x,
                    pending.position.y,
                    pending.position.z,
                    pending.radius,
                    pending.seed,
                    pending.remaining,
                ]
            }))
            .collect()
    }
    fn unpack(values: &[f32]) -> Option<Self> {
        if values.len() < LIMIT + 2
            || values.len() > LIMIT + 2 + 8 * 6
            || !(values.len() - LIMIT - 2).is_multiple_of(6)
            || values.iter().any(|value| !value.is_finite())
            || values[0].fract() != 0.0
            || !(0.0..LIMIT as f32).contains(&values[0])
            || values[1].fract() != 0.0
            || !(0.0..=65535.0).contains(&values[1])
        {
            return None;
        }
        let times: [f32; LIMIT] = values[2..LIMIT + 2].try_into().ok()?;
        if times.iter().any(|time| !(0.0..=120.0).contains(time)) {
            return None;
        }
        let pending = values[LIMIT + 2..]
            .as_chunks::<6>()
            .0
            .iter()
            .map(|record| {
                ((0.0..=2.0).contains(&record[3]) && (0.0..=2.0).contains(&record[5])).then_some(
                    Pending {
                        position: Vec3::new(record[0], record[1], record[2]),
                        radius: record[3],
                        seed: record[4],
                        remaining: record[5],
                    },
                )
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            cursor: values[0] as usize,
            seed: values[1] as u16,
            times,
            pending,
        })
    }
}

pub(super) fn frame(cx: &Cx, events: &[DamageEvent]) {
    let Some(generation) = cx.geometry.generation() else {
        return;
    };
    let mut state = cx.memory.load(STATE).unwrap_or_default();
    let delta = cx.input.delta().clamp(0.0, 1.0);
    for (index, time) in state.times.iter_mut().enumerate() {
        if *time > 0.0 {
            *time = (*time - delta).max(0.0);
            if *time == 0.0 {
                cx.geometry.remove(&format!("stain-{index}"));
            }
        }
    }
    let amount = cx.settings.number("stains").clamp(0.0, 3.0);
    if amount == 0.0 {
        for index in 0..LIMIT {
            cx.geometry.remove(&format!("stain-{index}"));
        }
        state = Stains::default();
    } else {
        for event in events
            .iter()
            .filter(|event| event.loss > 0 && event.position.is_some())
            .take(8 - state.pending.len())
        {
            state.seed = state.seed.wrapping_add(1);
            state.pending.push(Pending {
                position: event
                    .position
                    .expect("filtered positioned damage")
                    .map_to_scene()
                    + Vec3::UP * 1.6,
                radius: (0.22 + f32::from(event.loss) * 0.008).min(0.65) * amount.sqrt(),
                seed: f32::from(state.seed),
                remaining: 2.0,
            });
        }
        let mut processed = 0;
        state.pending.retain_mut(|pending| {
            pending.remaining = (pending.remaining - delta).max(0.0);
            if pending.remaining == 0.0 {
                return false;
            }
            if processed >= 2 {
                return true;
            }
            processed += 1;
            let spots = spots(*pending);
            let origins = spots
                .iter()
                .flat_map(|(center, radius)| {
                    [
                        Vec3::ZERO,
                        Vec3::new(*radius, 0.0, 0.0),
                        Vec3::new(-radius, 0.0, 0.0),
                        Vec3::new(0.0, 0.0, *radius),
                        Vec3::new(0.0, 0.0, -radius),
                    ]
                    .map(|offset| *center + offset)
                })
                .collect::<Vec<_>>();
            let Some(hits) = cx.geometry.floors(generation, &origins, 8.0) else {
                return true;
            };
            let mut mesh = Mesh::default();
            for (index, (center, radius)) in spots.into_iter().enumerate() {
                let mut triangles = Vec::new();
                for floor in hits[index * 5..index * 5 + 5].iter().flatten() {
                    if !triangles.contains(&floor.triangle) {
                        triangles.push(floor.triangle);
                        append(
                            &mut mesh,
                            center,
                            radius,
                            pending.seed + index as f32,
                            floor,
                        );
                    }
                }
            }
            if mesh.indices.is_empty() {
                return false;
            }
            if cx
                .geometry
                .replace(
                    &format!("stain-{}", state.cursor),
                    generation,
                    &mesh,
                    Material::default(),
                )
                .is_err()
            {
                return false;
            }
            state.times[state.cursor] = cx.settings.number("stain_lifetime").clamp(1.0, 120.0);
            state.cursor = (state.cursor + 1) % LIMIT;
            false
        });
    }
    cx.memory.save(STATE, Some(&state));
}

fn spots(pending: Pending) -> [(Vec3, f32); 7] {
    std::array::from_fn(|index| {
        if index == 0 {
            return (pending.position, pending.radius);
        }
        let angle = pending.seed * 2.399 + index as f32 * 2.399;
        let reach = pending.radius * (1.0 + index as f32 * 0.22);
        (
            pending.position + Vec3::new(angle.cos() * reach, 0.0, angle.sin() * reach),
            pending.radius * (0.12 + 0.03 * index as f32),
        )
    })
}

fn side(start: Vec3, end: Vec3, point: Vec3) -> f32 {
    (end.x - start.x) * (point.z - start.z) - (end.z - start.z) * (point.x - start.x)
}

fn append(mesh: &mut Mesh, center: Vec3, radius: f32, seed: f32, floor: &Floor) {
    let outline = (0..16)
        .map(|index| {
            let angle = index as f32 * std::f32::consts::TAU / 16.0;
            let reach = radius
                * (0.78 + 0.14 * (angle * 3.0 + seed).sin() + 0.08 * (angle * 5.0 - seed).sin());
            center + Vec3::new(angle.cos() * reach, 0.0, angle.sin() * reach)
        })
        .collect::<Vec<_>>();
    for sector in 0..outline.len() {
        append_sector(
            mesh,
            vec![
                center,
                outline[sector],
                outline[(sector + 1) % outline.len()],
            ],
            seed,
            floor,
        );
    }
}

fn append_sector(mesh: &mut Mesh, mut polygon: Vec<Vec3>, seed: f32, floor: &Floor) {
    let winding = side(floor.triangle[0], floor.triangle[1], floor.triangle[2]).signum();
    for edge in 0..3 {
        let start = floor.triangle[edge];
        let end = floor.triangle[(edge + 1) % 3];
        let mut clipped = Vec::new();
        for index in 0..polygon.len() {
            let first = polygon[index];
            let second = polygon[(index + 1) % polygon.len()];
            let first_side = side(start, end, first) * winding;
            let second_side = side(start, end, second) * winding;
            if first_side >= 0.0 {
                clipped.push(first);
            }
            if (first_side >= 0.0) != (second_side >= 0.0) {
                clipped.push(first + (second - first) * (first_side / (first_side - second_side)));
            }
        }
        polygon = clipped;
    }
    let base = mesh.vertices.len() as u32;
    for mut point in polygon.iter().copied() {
        point.y = floor.position.y
            - (floor.normal.x * (point.x - floor.position.x)
                + floor.normal.z * (point.z - floor.position.z))
                / floor.normal.y;
        mesh.vertices.push(Vertex {
            position: point + floor.normal * 0.012,
            normal: floor.normal,
            uv: [0.0, 0.0],
            color: [0.12 + 0.025 * seed.sin().abs(), 0.002, 0.0015, 1.0],
        });
    }
    for corner in 1..polygon.len().saturating_sub(1) {
        if side(polygon[0], polygon[corner], polygon[corner + 1]) > 1e-8 {
            mesh.indices
                .extend([base, base + corner as u32 + 1, base + corner as u32]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stains_are_clipped_to_sloped_support_in_both_windings() {
        let triangle = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(2.0, 1.0, 0.0),
        ];
        let normal = (triangle[1] - triangle[0])
            .cross(triangle[2] - triangle[0])
            .normalized()
            .unwrap();
        for triangle in [triangle, [triangle[2], triangle[1], triangle[0]]] {
            let floor = Floor {
                position: Vec3::new(0.0, 0.0, 0.0),
                normal,
                triangle,
            };
            let mut mesh = Mesh::default();
            append(&mut mesh, Vec3::new(0.1, 2.0, 0.1), 0.6, 1.0, &floor);
            assert!(!mesh.indices.is_empty());
            for indices in mesh.indices.as_chunks::<3>().0 {
                let [first, second, third] =
                    indices.map(|index| mesh.vertices[index as usize].position);
                assert!((second - first).cross(third - first).dot(normal) >= 0.0);
            }
            for vertex in mesh.vertices {
                let point = vertex.position - normal * 0.012;
                assert!(point.x >= -0.0001 && point.z >= -0.0001 && point.x + point.z <= 2.0001);
                assert!((point.y - point.x * 0.5).abs() < 0.0001);
            }
        }
    }
    #[test]
    fn bounded_state_roundtrips_and_rejects_bad_payloads() {
        let mut state = Stains::default();
        state.pending.push(Pending {
            position: Vec3::ZERO,
            radius: 0.4,
            seed: 1.0,
            remaining: 2.0,
        });
        let packed = state.pack();
        assert_eq!(Stains::unpack(&packed).unwrap().pack(), packed);
        assert!(Stains::unpack(&packed[..20]).is_none());
        let mut corrupt = packed;
        corrupt[0] = 64.0;
        assert!(Stains::unpack(&corrupt).is_none());
    }
}
