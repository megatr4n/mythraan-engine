// Diffuse coefficients already include the Lambert 1/pi normalization.
@group(0) @binding(4) var<uniform> environment_sh: array<vec4f, 9>;
@group(0) @binding(5) var environment_map: texture_cube<f32>;
@group(0) @binding(6) var environment_brdf: texture_2d<f32>;
@group(0) @binding(7) var environment_sampler: sampler;

fn environment_diffuse(n: vec3f) -> vec3f {
    let x = n.x;
    let y = n.y;
    let z = n.z;
    let irradiance = environment_sh[0].xyz * 0.282095
        + environment_sh[1].xyz * (0.488603 * y)
        + environment_sh[2].xyz * (0.488603 * z)
        + environment_sh[3].xyz * (0.488603 * x)
        + environment_sh[4].xyz * (1.092548 * x * y)
        + environment_sh[5].xyz * (1.092548 * y * z)
        + environment_sh[6].xyz * (0.315392 * (3.0 * z * z - 1.0))
        + environment_sh[7].xyz * (1.092548 * x * z)
        + environment_sh[8].xyz * (0.546274 * (x * x - y * y));
    return max(irradiance, vec3f(0.0));
}

fn pbr_indirect(normal: vec3f, view: vec3f, base: vec3f, metallic: f32, roughness: f32) -> vec3f {
    let nv = clamp(dot(normal, view), 0.0, 1.0);
    let f0 = mix(vec3f(0.04), base, metallic);
    let grazing = max(vec3f(1.0 - roughness), f0);
    let fresnel = f0 + (grazing - f0) * pow(1.0 - nv, 5.0);
    let diffuse = environment_diffuse(normal) * base * (1.0 - metallic) * (1.0 - fresnel);
    let direction = reflect(-view, normal);
    let mip = roughness * f32(textureNumLevels(environment_map) - 1u);
    let prefiltered = textureSampleLevel(environment_map, environment_sampler, direction, mip).rgb;
    let brdf = textureSampleLevel(environment_brdf, environment_sampler, vec2f(nv, roughness), 0.0).rg;
    let specular = prefiltered * (f0 * brdf.x + brdf.y);
    return diffuse + specular;
}
