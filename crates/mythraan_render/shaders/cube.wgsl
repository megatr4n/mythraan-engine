// One diagnostic draw uses a pass-local matrix block.
struct Matrices {
    model: mat4x4f,
    view: mat4x4f,
    projection: mat4x4f,
}

@group(0) @binding(0) var<uniform> matrices: Matrices;

struct VertexOutput {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) normal: vec3f,
    @location(1) uv: vec2f,
}

@vertex
fn vertex_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
) -> VertexOutput {
    return VertexOutput(
        matrices.projection * matrices.view * matrices.model * vec4f(position, 1.0),
        normal,
        uv,
    );
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4f {
    let face = input.normal * 0.5 + vec3f(0.5);
    let tint = vec3f(input.uv, 0.35);
    return vec4f(vec3f(0.05) + face * 0.60 + tint * 0.30, 1.0);
}
