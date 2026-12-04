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
    let line = 1.0 - smoothstep(width * 0.08, width * 0.70, distance);
    // Fade each direction before its periodic lines become undersampled.
    let visible = (1.0 - smoothstep(vec2f(0.20), vec2f(0.55), width)) * line;
    return max(visible.x, visible.y);
}

fn guide_spoke(pixel: vec2f, axis: vec2f) -> f32 {
    let tip = axis * 14.0;
    let along = clamp(dot(pixel, tip) / max(dot(tip, tip), 1e-4), 0.0, 1.0);
    let stroke = 1.0 - smoothstep(0.7, 1.6, length(pixel - tip * along));
    let end = 1.0 - smoothstep(1.8, 2.8, length(pixel - tip));
    return max(stroke, end);
}

fn axis_indicator(pixel: vec2f) -> vec3f {
    let radius = length(pixel);
    let muted_rim = mix(vec3f(0.056, 0.054, 0.051), vec3f(0.101, 0.096, 0.089),
        smoothstep(20.5, 22.5, radius));
    let x = guide_spoke(pixel, frame.view[0].xy);
    let y = guide_spoke(pixel, frame.view[1].xy);
    let z = guide_spoke(pixel, frame.view[2].xy);
    var color = mix(muted_rim, vec3f(0.5583, 0.1812, 0.1500), x);
    color = mix(color, vec3f(0.1946, 0.5149, 0.3050), y);
    color = mix(color, vec3f(0.1878, 0.3467, 0.6038), z);
    return mix(color, vec3f(0.46, 0.43, 0.39), 1.0 - smoothstep(1.0, 2.15, radius));
}

fn viewport_pixel(ndc: vec2f, grid_enabled: bool) -> ViewportPixel {
    let basis = transpose(mat3x3f(frame.view[0].xyz, frame.view[1].xyz, frame.view[2].xyz));
    let eye = basis * -frame.view[3].xyz;
    let ray = basis * vec3f(ndc.x / frame.projection[0].x, ndc.y / frame.projection[1].y, -1);
    let direction = normalize(ray);
    // Linear forms of the viewport's sRGB authoring swatches.
    let horizon = vec3f(0.82, 0.61, 0.44);
    let zenith = vec3f(0.055, 0.12, 0.23);
    let elevation = smoothstep(-0.035, 0.33, direction.y);
    var color = mix(horizon, zenith, elevation);
    color = mix(color, vec3f(0.24, 0.19, 0.16), smoothstep(0.0, 0.5, -direction.y));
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
        color = vec3f(0.218, 0.167, 0.143) *
            (vec3f(frame.light_direction_ambient.w) + visibility(ground, normal, incidence) * direct);
        let fade = 1.0 - smoothstep(10.0, 28.0, ground_t);
        if grid_enabled {
            let minor = filtered_grid(ground.xz, footprint, 1.0);
            let major = filtered_grid(ground.xz, footprint, 10.0);
            color = mix(color, vec3f(0.44, 0.37, 0.31), fade * max(0.20 * minor, 0.32 * major));
        }
        let width = max(footprint.yx, vec2f(1e-5));
        let axes = (1.0 - smoothstep(width * 0.12, width * 0.88, abs(ground.zx))) * fade;
        color = mix(color, vec3f(0.4287, 0.1845, 0.1651), axes.x * 0.62);
        color = mix(color, vec3f(0.1384, 0.2122, 0.3185), axes.y * 0.62);
        depth = near / ground_t;
    }
    let corner = (ndc + 1.0) / max(fwidth(ndc), vec2f(1e-6)) - vec2f(40);
    if length(corner) < 22.5 {
        // The opaque badge owns only this corner footprint in Main.
        return ViewportPixel(vec4f(axis_indicator(corner), 1), 1.0);
    }
    return ViewportPixel(vec4f(color, 1), depth);
}
