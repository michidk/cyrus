//! Execute the bundled optional water shader's surface contracts.
//! The evaluator lacks smoothstep; substitute its scalar definition for evaluation only.

fn shader() -> wesl::CompileResult {
    let source = include_str!("../../../../mods/modern-water/terrain_surface.wesl");
    let source = source.replace("smoothstep(", "water_test_smoothstep(");
    let source = format!(
        "{source}\nfn water_test_smoothstep(lower: f32, upper: f32, value: f32) -> f32 {{
            let weight = clamp((value - lower) / (upper - lower), 0.0, 1.0);
            return weight * weight * (3.0 - 2.0 * weight);
        }}"
    );
    wesl::CompileResult {
        syntax: source.replace("fn ", "@const fn ").parse().unwrap(),
        ..Default::default()
    }
}

fn sample(shader: &wesl::CompileResult, expression: &str) -> Vec<f32> {
    shader
        .eval(expression)
        .unwrap()
        .to_buffer()
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect()
}

#[test]
fn modern_water_slopes_follow_displacement_and_stay_bounded() {
    let shader = shader();
    for (horizontal, depth) in [(2.31, 7.18), (-3.17, 0.83), (91.27, -16.41)] {
        for seconds in [0.0, 9.3] {
            let surface = sample(
                &shader,
                &format!("water_wave(vec2({horizontal}f, {depth}f), {seconds}f, 2.0f, 3.0f, 0.0f)"),
            );
            assert!((0.0..=2.0).contains(&surface[0]));
            for axis in 0..2 {
                let offset = 0.01;
                let plus = sample(
                    &shader,
                    &format!(
                        "water_wave(vec2({:?}f, {:?}f), {seconds}f, 2.0f, 3.0f, 0.0f).x",
                        horizontal + if axis == 0 { offset } else { 0.0 },
                        depth + if axis == 1 { offset } else { 0.0 },
                    ),
                )[0];
                let minus = sample(
                    &shader,
                    &format!(
                        "water_wave(vec2({:?}f, {:?}f), {seconds}f, 2.0f, 3.0f, 0.0f).x",
                        horizontal - if axis == 0 { offset } else { 0.0 },
                        depth - if axis == 1 { offset } else { 0.0 },
                    ),
                )[0];
                assert!(((plus - minus) / (2.0 * offset) - surface[axis + 1]).abs() < 0.003);
            }
        }
    }
}

#[test]
fn modern_water_ripples_decorrelate_and_fade_in_the_distance() {
    let shader = shader();
    let mut origin = Vec::new();
    let mut shifted = Vec::new();
    for index in 0..32 {
        let horizontal = index as f32 * 0.37 + 0.23;
        for (samples, offset) in [(&mut origin, 0.0), (&mut shifted, 20.0)] {
            samples.extend(sample(
                &shader,
                &format!(
                    "water_ripple(vec2({:?}f, 8.31f), 4.7f, 5.0f)",
                    horizontal + offset,
                ),
            ));
        }
    }
    let energy: f32 = origin.iter().map(|value| value * value).sum();
    let difference: f32 = origin
        .iter()
        .zip(&shifted)
        .map(|(left, right)| (left - right).powi(2))
        .sum();
    assert!(energy > 0.1);
    assert!(difference > energy * 0.5);
    assert_eq!(
        sample(&shader, "water_ripple(vec2(2.31f, 8.31f), 4.7f, 220.0f)"),
        vec![0.0, 0.0]
    );
}
