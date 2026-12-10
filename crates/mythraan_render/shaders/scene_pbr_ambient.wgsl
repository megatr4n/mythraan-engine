fn pbr_indirect(normal: vec3f, view: vec3f, base: vec3f, metallic: f32, roughness: f32) -> vec3f {
    return base * ((1.0 - metallic) * frame.light_direction_ambient.w);
}
