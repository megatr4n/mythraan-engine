// Neutral sRGB authoring palette for the editor layout preview.
fn preview_linear(srgb_bytes: vec3f) -> vec3f {
    return pow((srgb_bytes / 255.0 + 0.055) / 1.055, vec3f(2.4));
}

@fragment
fn preview_plain(@location(0) ndc: vec2f) -> ViewportPixel {
    return preview_pixel(ndc, false);
}

@fragment
fn preview_grid(@location(0) ndc: vec2f) -> ViewportPixel {
    return preview_pixel(ndc, true);
}

fn preview_pixel(ndc: vec2f, grid_enabled: bool) -> ViewportPixel {
    let basis = transpose(mat3x3f(frame.view[0].xyz, frame.view[1].xyz, frame.view[2].xyz));
    let eye = basis * -frame.view[3].xyz;
    let ray = basis * vec3f(ndc.x / frame.projection[0].x, ndc.y / frame.projection[1].y, -1);
    let direction = normalize(ray);
    let horizon = studio_horizon_color();
    let zenith = preview_linear(vec3f(58, 68, 80));
    var color = mix(horizon, zenith, smoothstep(0.0, 0.36, direction.y));
    let sun = smoothstep(0.9985, 0.9992, dot(direction, frame.light_direction_ambient.xyz));
    color = mix(color, vec3f(1.0), sun);
    var depth = 1e-8;

    let near = frame.projection[3].z;
    let t = -eye.y / select(min(ray.y, -1e-5), max(ray.y, 1e-5), ray.y >= 0);
    let ground = eye + ray * t;
    let footprint = fwidth(ground.xz);
    if eye.y > 0.0 && ray.y < 0.0 && t >= near {
        depth = max(depth, near / t);
        let weight = smoothstep(1.0 / 62.0, 1.0 / 13.0, 1.0 / t);
        if weight > 0.0 {
            var albedo = preview_linear(vec3f(74));
            if grid_enabled {
                let minor = filtered_grid(ground.xz, footprint, 1.0);
                let major = filtered_grid(ground.xz, footprint, 10.0);
                let fade = 1.0 - smoothstep(9.0, 24.0, t);
                albedo = mix(albedo, preview_linear(vec3f(94)), fade * max(0.65 * minor, major));
            }
            let normal = vec3f(0, 1, 0);
            let incidence = max(frame.light_direction_ambient.y, 0.0);
            let direct = frame.light_color_intensity.rgb * frame.light_color_intensity.w * incidence;
            let light = vec3f(frame.light_direction_ambient.w) + visibility(ground, normal, incidence) * direct;
            color = mix(color, apply_distance_fog(albedo * light, ground), weight);
        }
    }
    let corner = (ndc + 1.0) / max(fwidth(ndc), vec2f(1e-6)) - vec2f(40);
    if length(corner) < 22.5 {
        return ViewportPixel(vec4f(axis_indicator(corner), 1), 1.0);
    }
    return ViewportPixel(vec4f(color, 1), depth);
}
