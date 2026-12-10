fn visibility(position: vec3f, normal: vec3f, incidence: f32) -> f32 {
    if incidence <= 0.0 || -(frame.view * vec4f(position, 1.0)).z > shadow.parameters.w {
        return 1.0;
    }
    return shadow_sample(position, normal, incidence, shadow, shadow_map);
}
