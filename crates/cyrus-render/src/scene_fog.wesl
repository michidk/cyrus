import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    mesh_functions,
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    pbr_types::{STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT, PbrInput},
};
@if(PREMULTIPLY_ALPHA)
import bevy_pbr::render::pbr_functions::premultiply_alpha;
@if(MODERN_LIGHTING)
import bevy_pbr::render::pbr_functions::apply_pbr_lighting;
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};
import package::scene_shading::{fog, point_sampled, scene_color, scene_fog_at_position};
import package::glide_fog::{fog_table_position, framebuffer_blend_integer, framebuffer_dither};
@if(VIEW_TRANSMISSION_TEXTURE)
import bevy_pbr::render::mesh_view_bindings::view_transmission_texture;
import package::model_lights::{apply_local_lights, load_model_material, model};
import package::sampling::{sample_encoded, sample_flat, sample_model, matches_chroma, color_channel};
import package::terrain_texture::texture_coordinates;
import package::camera_obstruction::discard_obstruction;


struct ModelVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec3<f32>,
    @location(4) @interpolate(flat) instance_index: u32,
    @location(5) @interpolate(flat) retained_solid: u32,
@if(VERTEX_TANGENTS)
    @location(14) world_tangent: vec4<f32>,
@if(PREPARED_MODEL)
    @location(6) @interpolate(flat) red: vec4<i32>,
@if(PREPARED_MODEL)
    @location(7) @interpolate(flat) green: vec4<i32>,
@if(PREPARED_MODEL)
    @location(8) @interpolate(flat) blue: vec4<i32>,
@if(PREPARED_MODEL)
    @location(9) @interpolate(flat) texture_a: vec4<u32>,
@if(PREPARED_MODEL)
    @location(10) @interpolate(flat) texture_b: vec4<u32>,
@if(PREPARED_MODEL)
    @location(11) @interpolate(flat) texture_c: vec4<u32>,
@if(PREPARED_MODEL)
    @location(12) @interpolate(flat) texture_d: vec4<u32>,
@if(PREPARED_MODEL)
    @location(13) @interpolate(flat) texture_e: vec4<u32>,
};

@vertex
fn vertex(raw: Vertex,
@if(UPSTREAM_TINT)
    @location(15) upstream_tint: vec3<f32>,
@if(PREPARED_MODEL)
    @location(6) projected: vec4<f32>,
@if(PREPARED_MODEL)
    @location(7) red: vec4<i32>,
@if(PREPARED_MODEL)
    @location(8) green: vec4<i32>,
@if(PREPARED_MODEL)
    @location(9) blue: vec4<i32>,
@if(PREPARED_MODEL)
    @location(10) texture_a: vec4<u32>,
@if(PREPARED_MODEL)
    @location(11) texture_b: vec4<u32>,
@if(PREPARED_MODEL)
    @location(12) texture_c: vec4<u32>,
@if(PREPARED_MODEL)
    @location(13) texture_d: vec4<u32>,
@if(PREPARED_MODEL)
    @location(14) texture_e: vec4<u32>,
) -> ModelVertex {
    load_model_material(raw.instance_index);
    let vertex = decompress_vertex(raw, raw.instance_index);
    let transform = mesh_functions::get_world_from_local(raw.instance_index);
    var out: ModelVertex;
    out.world_position = mesh_functions::mesh_position_local_to_world(transform, vec4(vertex.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
@if(PREPARED_MODEL) {
    out.red = red;
    out.green = green;
    out.blue = blue;
    out.texture_a = texture_a;
    out.texture_b = texture_b;
    out.texture_c = texture_c;
    out.texture_d = texture_d;
    out.texture_e = texture_e;
    out.position = view.clip_from_view * vec4(0.0, 0.0, -projected.z, 1.0);
    out.position.x = (projected.x / view.viewport.z * 2.0 - 1.0) * out.position.w;
    out.position.y = (1.0 - projected.y / view.viewport.w * 2.0) * out.position.w;
}
    // The original model matrix acts directly on normals, retaining their magnitude.
    out.normal = (transform * vec4(vertex.normal, 0.0)).xyz;
    // Physically based lighting needs unit world normals.
@if(MODERN_LIGHTING)
    out.normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, raw.instance_index);
    out.uv = vertex.uv;
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(transform, vertex.tangent, raw.instance_index);
    let weight = max(0.0, -dot(fog.direction.xyz, out.normal));
    var color = fog.ambient.xyz + vec3(vertex.uv_b.x) + weight * fog.directional.xyz;
    var tint = vec3(vertex.uv_b.y);
    if model.solid_color.w != 0.0 { tint = model.solid_color.rgb / 256.0; }
    out.retained_solid = u32(model.solid_color.w);
@if(VERTEX_COLORS) {
    color = vertex.color.rgb * 255.0;
    tint = vec3(1.0);
    out.retained_solid = u32(vertex.color.a);
}
    // Prepared model RGB has already received source-corner lighting and clipping.
    if model.compositing.z != 0.0 {
        color = model.solid_color.rgb;
        tint = vec3(1.0);
        out.retained_solid = u32(model.solid_color.w);
    } else if vertex.uv_b.x >= 0.0 {
        color = apply_local_lights(color, vertex.position, vertex.normal, transform);
    }
    // Cancel perspective weighting for screen-linear vertex RGB, including WebGL.
    out.color = clamp(color, vec3(0.0), vec3(255.0)) * (tint / 255.0) * out.position.w;
    // Modern lighting replaces the vertex light; the tint is the surface colour.
@if(MODERN_LIGHTING)
    out.color = clamp(tint, vec3(0.0), vec3(1.0)) * out.position.w;
@if(MODERN_LIGHTING && UPSTREAM_TINT)
    out.color = upstream_tint * out.position.w;
    out.instance_index = raw.instance_index;
    return out;
}

// Light a glowing lamp gives off on top of its texture: the base material's emissive strength on
// the bright texels only, so a lantern's glass or a flame glows and its frame does not. The
// strength is zero except on the lamps `modern_lighting::glow` finds.
fn lamp_glow(input: PbrInput, rgb: vec3<f32>, linear: vec3<f32>) -> vec3<f32> {
    let strength = input.material.emissive.r;
    if strength <= 0.0 { return vec3(0.0); }
    return linear * strength * smoothstep(0.55, 0.9, max(rgb.r, max(rgb.g, rgb.b)));
}

// The surface lit by Bevy's lights as a matte material, then the scene fog.
@if(MODERN_LIGHTING)
fn modern_lit(input: PbrInput, albedo: vec3<f32>, depth: f32) -> vec3<f32> {
    var lit = input;
    lit.material.base_color = vec4(albedo, 1.0);
    lit.material.emissive = vec4(0.0);
    lit.material.metallic = 0.0;
    lit.material.perceptual_roughness = 1.0;
    lit.material.reflectance = vec3(0.0);
    let glow = lamp_glow(input, linear_to_srgb(albedo), albedo);
    return scene_fog_at_position(apply_pbr_lighting(lit).rgb + glow, depth, fog_table_position(depth));
}

@fragment
fn fragment(in: ModelVertex, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    load_model_material(in.instance_index);
    if model.surface.y == 0.0 && discard_obstruction(in.world_position.xyz, in.position.xy, view.world_position, fog.obstruction) { discard; }
    let depth = -(view.view_from_world * in.world_position).z * 20.0;
    if depth < fog.clipping.x || depth > fog.clipping.y { discard; }
    var surface: VertexOutput;
    surface.position = in.position;
    surface.world_position = in.world_position;
    surface.world_normal = in.normal;
    surface.uv = in.uv;
@if(VERTEX_TANGENTS)
    surface.world_tangent = in.world_tangent;
@if(VERTEX_COLORS)
    surface.color = vec4(1.0);
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    surface.instance_index = in.instance_index;
    let input = pbr_input_from_standard_material(surface, is_front);
    var base = input.material.base_color;
    if model.parameters.w < 0.0 {
        base = alpha_discard(input.material.flags, input.material.alpha_cutoff, base);
    } else {
        base.a = 1.0;
    }
    var texture_rgb = linear_to_srgb(base.rgb);
    var texture_key = model.chroma_key.rgb;
    if model.parameters.w >= 0.0 && (input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        texture_rgb = sample_encoded(surface.uv, point_sampled() || (u32(model.parameters.w) & 1u) != 0u, false, select(vec3(-1.0), model.chroma_key.rgb, model.chroma_key.w != 0.0));
        if model.compositing.x >= 0.0 {
            texture_rgb = sample_flat(surface.uv);
            texture_key = vec3(0.0);
        }
    }
@if(PREPARED_MODEL) {
    if model.texture_layout.x != 0u {
        let offset = vec2<i32>(floor(in.position.xy - view.viewport.xy)) - vec2(in.red.w, in.green.w);
        let coordinate = texture_coordinates(in.texture_a, in.texture_b, in.texture_c, in.texture_d, in.texture_e, offset);
        // Prepared texels are six-bit world palette colours; index zero, the default key, is black.
        texture_key = select(vec3(0.0), floor(model.chroma_key.rgb / 4.0) * 4.0, model.chroma_key.w > 1.0);
        texture_rgb = sample_model(coordinate, model.texture_layout, u32(model.texture_scale.z), point_sampled() || (u32(model.parameters.w) & 1u) != 0u, vec3(0.0), texture_key);
    }
}
    if model.chroma_key.w != 0.0 && in.retained_solid == 0u && matches_chroma(texture_rgb, texture_key) {
        discard;
    }
    texture_rgb = select(texture_rgb, vec3(1.0), in.retained_solid != 0u);
@if(MODERN_LIGHTING) {
    var lit_out: FragmentOutput;
    // Calm water writes a zero alpha, which the modern screen pass reflects without ripples; only
    // where it faces up, so a waterfall does not mirror like a pool.
    lit_out.color = vec4(modern_lit(input, srgb_to_linear(texture_rgb) * (in.color * in.position.w), depth), select(base.a, 0.0, model.surface.x != 0.0 && input.N.y > 0.7));
    return lit_out;
}
    let framebuffer_pixel = vec2<u32>(in.position.xy - view.viewport.xy);
    var encoded = texture_rgb * (in.color * in.position.w);
@if(PREPARED_MODEL) {
    let offset = vec2<i32>(floor(in.position.xy - view.viewport.xy)) - vec2(in.red.w, in.green.w);
    let light = vec3(color_channel(in.red, offset), color_channel(in.green, offset), color_channel(in.blue, offset));
    encoded = floor(round(texture_rgb * 255.0) * (light + vec3(1.0)) / 256.0) / 255.0;
}
    let color = srgb_to_linear(encoded);
    var out: FragmentOutput;
    out.color = vec4(scene_color(color, depth), base.a);
@if(VIEW_TRANSMISSION_TEXTURE) {
    if model.compositing.x >= 0.0 {
        var result = scene_fog_at_position(color, depth, fog_table_position(depth));
        if model.compositing.x < 254.0 {
            let destination = textureLoad(view_transmission_texture, vec2<i32>(in.position.xy), 0).rgb;
            result = framebuffer_blend_integer(destination, linear_to_srgb(result), u32(model.compositing.x) & 255u, framebuffer_pixel);
        }
        out.color = vec4(result, 1.0);
    }
}
    out.color = vec4(out.color.rgb + lamp_glow(input, texture_rgb, color), out.color.a);
    out.color = vec4(framebuffer_dither(out.color.rgb, framebuffer_pixel), out.color.a);
@if(PREMULTIPLY_ALPHA) {
    out.color = premultiply_alpha(input.material.flags, out.color);
}
    return out;
}
