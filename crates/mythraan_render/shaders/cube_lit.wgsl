struct FrameUniform {
    model: mat4x4f,
    view: mat4x4f,
    projection: mat4x4f,
    light_direction_ambient: vec4f,
    light_color_intensity: vec4f,
}

struct Material {
    base: vec4f,
}

@group(0) @binding(0) var<uniform> frame: FrameUniform;
@group(1) @binding(0) var<uniform> material: Material;

struct VertexOutput {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) world_normal: vec3f,
}

@vertex
fn vertex_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
) -> VertexOutput {
    return VertexOutput(
        frame.projection * frame.view * frame.model * vec4f(position, 1.0),
        (frame.model * vec4f(normal, 0.0)).xyz,
    );
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4f {
    let normal = normalize(input.world_normal);
    let incidence = max(dot(normal, frame.light_direction_ambient.xyz), 0.0);
    let direct = frame.light_color_intensity.xyz * (frame.light_color_intensity.w * incidence);
    let linear_rgb = material.base.rgb * (vec3f(frame.light_direction_ambient.w) + direct);
    return vec4f(linear_rgb, material.base.a);
}
