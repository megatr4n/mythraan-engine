@group(0) @binding(0) var scene_color: texture_2d<f32>;

struct ScreenVertex {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> ScreenVertex {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    let clip = corners[index];
    return ScreenVertex(vec4f(clip, 0.0, 1.0), clip * vec2f(0.5, -0.5) + 0.5);
}

@fragment
fn fragment_main(input: ScreenVertex) -> @location(0) vec4f {
    let texel = vec2i(input.uv * vec2f(textureDimensions(scene_color)));
    let exposure = 1.0;
    let x = max(textureLoad(scene_color, texel, 0).rgb * exposure, vec3f(0.0));
    // Filmic fit by Krzysztof Narkowicz, used under CC0.
    let mapped = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
    return vec4f(clamp(mapped, vec3f(0.0), vec3f(1.0)), 1.0);
}
