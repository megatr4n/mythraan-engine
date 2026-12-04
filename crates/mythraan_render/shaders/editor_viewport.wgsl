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
    return viewport_pixel(ndc);
}

fn viewport_pixel(ndc: vec2f) -> ViewportPixel {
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
    if eye.y > 0 && ray.y < 0 && ground_t >= near && all(abs(ground.xz) <= vec2f(20)) {
        let normal = vec3f(0, 1, 0);
        let incidence = max(frame.light_direction_ambient.y, 0.0);
        let direct = frame.light_color_intensity.rgb * frame.light_color_intensity.w * incidence;
        color = vec3f(0.31, 0.30, 0.29) *
            (vec3f(frame.light_direction_ambient.w) + visibility(ground, normal, incidence) * direct);
        depth = near / ground_t;
    }
    return ViewportPixel(vec4f(color, 1), depth);
}
