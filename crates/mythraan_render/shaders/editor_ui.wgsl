// Editor-only pipeline. Group 0 contains the UI atlas and its linear sampler.
@group(0) @binding(0) var atlas: texture_2d<f32>;
@group(0) @binding(1) var atlas_sampler: sampler;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
}

@vertex
fn vs_main(@location(0) position: vec2f, @location(1) uv: vec2f, @location(2) color: vec4f) -> Vertex {
    return Vertex(vec4f(position, 0.0, 1.0), uv, color);
}

@fragment
fn fs_main(vertex: Vertex) -> @location(0) vec4f {
    let srgb = vertex.color * textureSample(atlas, atlas_sampler, vertex.uv);
    let source = srgb.rgb / max(srgb.a, 1e-6);
    let linear = select(source / 12.92, pow((source + 0.055) / 1.055, vec3f(2.4)), source > vec3f(0.04045));
    return vec4f(linear * srgb.a, srgb.a);
}
