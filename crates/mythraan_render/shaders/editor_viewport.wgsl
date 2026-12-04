struct ViewportPixel {
    @location(0) color: vec4f,
    @builtin(frag_depth) depth: f32,
}

struct ViewportVertex {
    @builtin(position) clip: vec4f,
    @location(0) ndc: vec2f,
}

@vertex
fn viewport_vertex(@builtin(vertex_index) index: u32) -> ViewportVertex {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    let ndc = corners[index];
    return ViewportVertex(vec4f(ndc, 0, 1), ndc);
}

@fragment
fn viewport_plain(
    @location(0) ndc: vec2f,
) -> ViewportPixel {
    return viewport_pixel(ndc, false);
}

@fragment
fn viewport_grid(@location(0) ndc: vec2f) -> ViewportPixel {
    return viewport_pixel(ndc, true);
}

fn filtered_grid(position: vec2f, footprint: vec2f, spacing: f32) -> f32 {
    let distance = abs(fract(position / spacing + 0.5) - 0.5);
    let width = max(footprint / spacing, vec2f(1e-5));
    let line = 1.0 - smoothstep(width * 0.10, width * 0.95, distance);
    // Fade each direction before its periodic lines become undersampled.
    let visible = (1.0 - smoothstep(vec2f(0.20), vec2f(0.55), width)) * line;
    return max(visible.x, visible.y);
}

fn upright_axis_hit(eye: vec3f, ray: vec3f, near: f32, radius: f32) -> f32 {
    // The guides are drawn in Main, so they cannot cast scene shadows.
    let divisor = select(min(ray, vec3f(-1e-6)), max(ray, vec3f(1e-6)), ray >= vec3f(0));
    let a = (vec3f(-radius, 0, -radius) - eye) / divisor;
    let b = (vec3f(radius, 4, radius) - eye) / divisor;
    let low = min(a, b);
    let high = max(a, b);
    let enter = max(low.x, max(low.y, low.z));
    let leave = min(high.x, min(high.y, high.z));
    return select(0.0, near / max(enter, near), enter >= near && enter <= leave);
}

fn viewport_pixel(ndc: vec2f, grid_enabled: bool) -> ViewportPixel {
    let basis = transpose(mat3x3f(frame.view[0].xyz, frame.view[1].xyz, frame.view[2].xyz));
    let eye = basis * -frame.view[3].xyz;
    let ray = basis * vec3f(ndc.x / frame.projection[0].x, ndc.y / frame.projection[1].y, -1);
    let direction = normalize(ray);
    let horizon = vec3f(0.40, 0.54, 0.66);
    let zenith = vec3f(0.032, 0.115, 0.26);
    let elevation = smoothstep(0.0, 0.84, direction.y);
    var color = mix(horizon, zenith, elevation);
    color = mix(color, vec3f(0.13, 0.16, 0.19), smoothstep(0.0, 0.5, -direction.y));
    let alignment = dot(direction, frame.light_direction_ambient.xyz);
    let sun = smoothstep(0.9985, 0.9992, alignment);
    color = mix(color, vec3f(1.0, 0.91, 0.69), sun);
    var depth = 1e-8;

    let near = frame.projection[3].z;
    let ground_t = -eye.y / select(min(ray.y, -1e-5), max(ray.y, 1e-5), ray.y >= 0);
    let ground = eye + ray * ground_t;
    let footprint = fwidth(ground.xz);
    if eye.y > 0 && ray.y < 0 && ground_t >= near && all(abs(ground.xz) <= vec2f(20)) {
        let normal = vec3f(0, 1, 0);
        let incidence = max(frame.light_direction_ambient.y, 0.0);
        let direct = frame.light_color_intensity.rgb * frame.light_color_intensity.w * incidence;
        color = vec3f(0.31, 0.30, 0.29) *
            (vec3f(frame.light_direction_ambient.w) + visibility(ground, normal, incidence) * direct);
        if grid_enabled {
            let minor = filtered_grid(ground.xz, footprint, 1.0);
            let major = filtered_grid(ground.xz, footprint, 10.0);
            color = mix(color, vec3f(0.32, 0.37, 0.43), minor * 0.42);
            color = mix(color, vec3f(0.57, 0.63, 0.70), major * 0.74);
        }
        let width = max(footprint.yx, vec2f(1e-5));
        let axes = 1.0 - smoothstep(width * 0.18, width * 1.10, abs(ground.zx));
        color = mix(color, vec3f(0.82, 0.035, 0.033), axes.x);
        color = mix(color, vec3f(0.035, 0.20, 0.92), axes.y);
        depth = near / ground_t;
    }
    // Keep the finite Y guide readable at different viewport resolutions.
    let axis_mid_depth = -(frame.view * vec4f(0, 2, 0, 1)).z;
    let axis_radius = clamp(axis_mid_depth * fwidth(ndc.y) / frame.projection[1].y, 0.018, 0.20);
    let y_depth = upright_axis_hit(eye, ray, near, axis_radius);
    if y_depth > depth {
        color = vec3f(0.05, 0.78, 0.15);
        depth = y_depth;
    }
    return ViewportPixel(vec4f(color, 1), depth);
}
