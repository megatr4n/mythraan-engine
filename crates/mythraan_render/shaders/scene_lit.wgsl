struct FrameUniform {
    view: mat4x4f,
    projection: mat4x4f,
    light_direction_ambient: vec4f,
    light_color_intensity: vec4f,
    eye: vec4f,
    fog: vec4f,
}

struct Material {
    base: vec4f,
    // Metallic factor, roughness factor, PBR mode, padding.
    surface: vec4f,
}

struct Object {
    model: mat4x4f,
    normal: mat3x3f,
}

@group(2) @binding(0) var<storage, read> objects: array<Object>;

@group(0) @binding(0) var<uniform> frame: FrameUniform;
@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var base_color_image: texture_2d<f32>;
@group(1) @binding(2) var base_color_sampler: sampler;
@group(1) @binding(3) var surface_image: texture_2d<f32>;
@group(1) @binding(4) var surface_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) world_normal: vec3f,
    @location(1) world_position: vec3f,
    @location(2) uv: vec2f,
}

@vertex
fn vertex_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let object = objects[instance];
    let world_position = object.model * vec4f(position, 1.0);
    return VertexOutput(
        frame.projection * frame.view * object.model * vec4f(position, 1.0),
        object.normal * normal,
        world_position.xyz,
        uv,
    );
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4f {
    let normal = normalize(input.world_normal);
    let incidence = max(dot(normal, frame.light_direction_ambient.xyz), 0.0);
    let direct = frame.light_color_intensity.xyz * (frame.light_color_intensity.w * incidence);
    let base = material.base.rgb * textureSample(base_color_image, base_color_sampler, input.uv).rgb;
    if material.surface.z != 0.0 {
        let linear_rgb = metallic_roughness_lighting(input, normal, incidence, base, 1.0);
        return vec4f(apply_distance_fog(linear_rgb, input.world_position), material.base.a);
    }
    let linear_rgb = base * (vec3f(frame.light_direction_ambient.w) + direct);
    return vec4f(apply_distance_fog(linear_rgb, input.world_position), material.base.a);
}
