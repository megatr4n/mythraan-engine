struct FrameUniform {
    view: mat4x4f,
    projection: mat4x4f,
    light_direction_ambient: vec4f,
    light_color_intensity: vec4f,
}

struct ShadowUniform {
    light_vp: mat4x4f,
    parameters: vec4f,
}
@group(0) @binding(1) var<uniform> shadow: ShadowUniform;
@group(0) @binding(2) var shadow_map: texture_depth_2d;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;

struct Material {
    base: vec4f,
}

struct Object {
    model: mat4x4f,
    normal: mat3x3f,
}

@group(2) @binding(0) var<storage, read> objects: array<Object>;

@group(0) @binding(0) var<uniform> frame: FrameUniform;
@group(1) @binding(0) var<uniform> material: Material;

struct VertexOutput {
    @builtin(position) position: vec4f,
    @location(1) world_position: vec3f,
    @location(0) @interpolate(flat) world_normal: vec3f,
}

@vertex
fn vertex_main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let object = objects[instance];
    return VertexOutput(
        frame.projection * frame.view * object.model * vec4f(position, 1.0),
        (object.model * vec4f(position,1.0)).xyz,
        object.normal * normal,
    );
}

@vertex
fn caster(@location(0) position: vec3f, @builtin(instance_index) instance:u32) -> @builtin(position) vec4f {
    return shadow.light_vp * objects[instance].model * vec4f(position,1.0);
}

fn visibility(position:vec3f, normal:vec3f, incidence:f32) -> f32 {
    if -(frame.view * vec4f(position,1)).z > shadow.parameters.w { return 1.0; }
    let projected = shadow.light_vp * vec4f(position,1.0);
    let uv = projected.xy * vec2f(0.5,-0.5) + 0.5;
    if any(uv < vec2f(0)) || any(uv > vec2f(1)) || projected.z < 0.0 || projected.z > 1.0 {return 1.0;}
    return textureSampleCompareLevel(shadow_map,shadow_sampler,uv,projected.z);
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4f {
    let normal = normalize(input.world_normal);
    let incidence = max(dot(normal, frame.light_direction_ambient.xyz), 0.0);
    let direct = frame.light_color_intensity.xyz * (frame.light_color_intensity.w * incidence);
    let linear_rgb = material.base.rgb * (vec3f(frame.light_direction_ambient.w) + visibility(input.world_position,normal,incidence) * direct);
    return vec4f(linear_rgb, material.base.a);
}
