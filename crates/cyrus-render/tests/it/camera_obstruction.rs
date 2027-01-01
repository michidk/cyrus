//! Execute the optional camera-obstruction shader with controlled geometry.
fn shader(source: &str) -> wesl::CompileResult {
    wesl::CompileResult {
        syntax: source.replace("fn ", "@const fn ").parse().unwrap(),
        ..Default::default()
    }
}

fn discarded(
    shader: &wesl::CompileResult,
    position: [f32; 3],
    pixel: [u32; 2],
    radius: f32,
) -> bool {
    let expression = format!(
        "select(0.0f, 1.0f, discard_obstruction(vec3({:?}f, {:?}f, {:?}f), vec2({}.0f, {}.0f), vec3(0.0f), vec4(0.0f, 0.0f, 10.0f, {:?}f)))",
        position[0], position[1], position[2], pixel[0], pixel[1], radius,
    );
    let buffer = shader.eval(&expression).unwrap().to_buffer().unwrap();
    f32::from_le_bytes(buffer[..4].try_into().unwrap()) != 0.0
}

#[test]
fn camera_dither_only_cuts_foreground_obstructions() {
    let shader = shader(include_str!(
        "../../../../mods/camera-dither/camera_obstruction.wesl"
    ));
    assert!(discarded(&shader, [0.0, 0.0, 5.0], [1, 1], 1.5));
    assert!(discarded(&shader, [0.0, 0.0, 9.0], [1, 1], 1.5));
    assert!(discarded(&shader, [0.0, 0.0, 5.0], [1, 1], 12.0));
    for (position, radius) in [
        ([0.0, 0.0, 12.0], 1.5),
        ([2.0, 0.0, 5.0], 1.5),
        ([0.0, 0.0, -5.0], 1.5),
        ([0.0, 0.0, 5.0], 0.0),
    ] {
        assert!(!discarded(&shader, position, [1, 1], radius));
    }
    let count = (0..4)
        .flat_map(|horizontal| (0..4).map(move |vertical| [horizontal, vertical]))
        .filter(|pixel| discarded(&shader, [0.0, 0.0, 5.0], *pixel, 1.5))
        .count();
    assert_eq!(count, 12);
}

#[test]
fn camera_obstruction_builtin_keeps_the_original_surface() {
    let shader = shader(include_str!("../../src/camera_obstruction.wesl"));
    assert!(!discarded(&shader, [0.0, 0.0, 5.0], [1, 1], 1.5));
}
