fn studio_horizon_color() -> vec3f {
    return pow((vec3f(124, 132, 141) / 255.0 + 0.055) / 1.055, vec3f(2.4));
}

fn apply_distance_fog(linear_rgb: vec3f, world_position: vec3f) -> vec3f {
    if frame.fog.z == 0.0 {
        return linear_rgb;
    }
    let distance = max(length(world_position - frame.eye.xyz) - frame.fog.x, 0.0);
    let weight = 1.0 - exp2(-distance * frame.fog.y);
    return mix(linear_rgb, studio_horizon_color(), weight);
}
