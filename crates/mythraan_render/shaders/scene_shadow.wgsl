struct FrameUniform {
    view: mat4x4f,
    projection: mat4x4f,
    light_direction_ambient: vec4f,
    light_color_intensity: vec4f,
    eye: vec4f,
    fog: vec4f,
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
    @location(1) world_position: vec3f,
    @location(0) @interpolate(flat) world_normal: vec3f,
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
        frame.projection * frame.view * world_position,
        world_position.xyz,
        object.normal * normal,
        uv,
    );
}

@vertex
fn caster(@location(0) position: vec3f, @builtin(instance_index) instance: u32) -> @builtin(position) vec4f {
    return shadow.light_vp * objects[instance].model * vec4f(position, 1.0);
}

fn visibility(position: vec3f, normal: vec3f, incidence: f32) -> f32 {
    if incidence <= 0.0 || -(frame.view * vec4f(position, 1.0)).z > shadow.parameters.w {
        return 1.0;
    }
    let receiver = position + normal * (shadow.parameters.y * shadow.parameters.z * (1.0 - incidence));
    let projected = shadow.light_vp * vec4f(receiver, 1.0);
    let uv = projected.xy * vec2f(0.5, -0.5) + 0.5;
    if any(uv < vec2f(0)) || any(uv > vec2f(1)) || projected.z < 0.0 || projected.z > 1.0 {
        return 1.0;
    }
    if shadow.parameters.x == 0.0 {
        return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, projected.z);
    }
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let tap = uv + vec2f(f32(x), f32(y)) * shadow.parameters.x;
            if all(tap >= vec2f(0)) && all(tap < vec2f(1)) {
                sum += textureSampleCompareLevel(shadow_map, shadow_sampler, tap, projected.z);
            } else {
                sum += 1.0;
            }
        }
    }
    return sum / 9.0;
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4f {
    let normal = normalize(input.world_normal);
    let incidence = max(dot(normal, frame.light_direction_ambient.xyz), 0.0);
    let direct = frame.light_color_intensity.xyz * (frame.light_color_intensity.w * incidence);
    let shadow_visibility = visibility(input.world_position, normal, incidence);
    let base = material.base.rgb * textureSample(base_color_image, base_color_sampler, input.uv).rgb;
    if material.surface.z != 0.0 {
        let linear_rgb = metallic_roughness_lighting(input, normal, incidence, base, shadow_visibility);
        return vec4f(apply_distance_fog(linear_rgb, input.world_position), material.base.a);
    }
    let linear_rgb = base * (vec3f(frame.light_direction_ambient.w) + shadow_visibility * direct);
    return vec4f(apply_distance_fog(linear_rgb, input.world_position), material.base.a);
}
