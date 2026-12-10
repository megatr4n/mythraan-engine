@group(0) @binding(8) var<uniform> far_shadow: ShadowUniform;
@group(0) @binding(9) var far_shadow_map: texture_depth_2d;

fn visibility(position: vec3f, normal: vec3f, incidence: f32) -> f32 {
    let depth = -(frame.view * vec4f(position, 1.0)).z;
    if incidence <= 0.0 || depth > far_shadow.parameters.w {
        return 1.0;
    }
    let near_end = shadow.parameters.w;
    let far_start = near_end - 2.0;
    if depth <= far_start {
        return shadow_sample(position, normal, incidence, shadow, shadow_map);
    }
    if depth >= near_end {
        return shadow_sample(position, normal, incidence, far_shadow, far_shadow_map);
    }
    let near_visibility = shadow_sample(position, normal, incidence, shadow, shadow_map);
    let far_visibility = shadow_sample(position, normal, incidence, far_shadow, far_shadow_map);
    return mix(near_visibility, far_visibility, smoothstep(far_start, near_end, depth));
}
