// Shared by the lit, shadowed and Studio scene entry points.
fn metallic_roughness_lighting(
    input: VertexOutput, normal: vec3f, incidence: f32, base: vec3f, shadow_visibility: f32,
) -> vec3f {
    let packed = textureSample(surface_image, surface_sampler, input.uv);
    let metallic = material.surface.x * packed.b;
    let roughness = max(0.09, material.surface.y * packed.g);
    let to_eye = frame.eye.xyz - input.world_position;
    let eye_length2 = dot(to_eye, to_eye);
    let view = select(normal, to_eye * inverseSqrt(max(eye_length2, 1e-10)), eye_length2 > 1e-10);
    let ambient = pbr_indirect(normal, view, base, metallic, roughness);
    if incidence <= 0.0 || eye_length2 <= 1e-10 {
        return ambient;
    }
    let nv = dot(normal, view);
    let half_sum = frame.light_direction_ambient.xyz + view;
    let half_length2 = dot(half_sum, half_sum);
    if nv <= 0.0 || half_length2 <= 1e-10 {
        return ambient;
    }
    let half_direction = half_sum * inverseSqrt(half_length2);
    let nh = clamp(dot(normal, half_direction), 0.0, 1.0);
    let vh = clamp(dot(view, half_direction), 0.0, 1.0);

    let pi = 3.14159265;
    let alpha = roughness * roughness;
    let alpha2 = alpha * alpha;
    let denominator = (1.0 - nh * nh) + nh * nh * alpha2;
    let distribution = alpha2 / (pi * denominator * denominator);
    let masked_view = incidence * sqrt(nv * nv * (1.0 - alpha2) + alpha2);
    let masked_light = nv * sqrt(incidence * incidence * (1.0 - alpha2) + alpha2);
    let visibility = 0.5 / max(masked_view + masked_light, 1e-5);
    let f0 = mix(vec3f(0.04), base, metallic);
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    let diffuse = (1.0 - fresnel) * base * ((1.0 - metallic) / pi);
    let direct = frame.light_color_intensity.xyz *
        (frame.light_color_intensity.w * incidence * shadow_visibility);
    return ambient + direct * (diffuse + distribution * visibility * fresnel);
}
