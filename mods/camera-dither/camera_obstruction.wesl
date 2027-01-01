fn discard_obstruction(position: vec3<f32>, pixel: vec2<f32>, eye: vec3<f32>, focus: vec4<f32>) -> bool {
    if focus.w <= 0.0 { return false; }
    let axis = focus.xyz - eye;
    let distance = length(axis);
    if distance <= 0.0 { return false; }
    let direction = axis / distance;
    let offset = position - eye;
    let along = dot(offset, direction);
    if along <= 0.0 || along >= distance { return false; }
    let radius = focus.w * along / distance;
    let radial = offset - direction * along;
    if dot(radial, radial) >= radius * radius { return false; }
    return u32(pixel.x) % 2u != 0u || u32(pixel.y) % 2u != 0u;
}
