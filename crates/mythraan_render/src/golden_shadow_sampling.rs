use mythraan_gpu::{
    BindGroupEntry, Binding, BindingKind, BindingLayout, BufferKind, BufferUpload, ColorFormat,
    DepthFormat, Gpu, IndexedBatch, IndexedScene, RenderPipelineDesc, ScenePasses, ShadowPass,
    ShadowPipelineDesc, Visibility,
};
use mythraan_math::glam::Mat4;

use super::block_on;
use std::{error::Error, io};

async fn visibility_samples() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut gpu = Gpu::open_headless().await?;
    let map = gpu.create_sampled_depth([16; 2], DepthFormat::Depth32Float)?;
    let sampler = gpu.create_shadow_sampler().await?;
    let frame = gpu.create_buffer(192, BufferKind::Uniform).await?;
    let light = gpu.create_buffer(80, BufferKind::Uniform).await?;
    let layout = |binding, kind| BindingLayout {
        binding,
        kind,
        visibility: Visibility::Graphics,
    };
    let bind = |binding, resource| BindGroupEntry { binding, resource };
    let light_binding = bind(1, Binding::Buffer(&light));
    let reader_layout = gpu
        .create_bind_group_layout(&[
            layout(0, BindingKind::Uniform),
            layout(1, BindingKind::Uniform),
            layout(2, BindingKind::DepthTexture),
            layout(3, BindingKind::ComparisonSampler),
        ])
        .await?;
    let reader = gpu
        .create_bind_group(
            &reader_layout,
            &[
                bind(0, Binding::Buffer(&frame)),
                light_binding,
                bind(2, Binding::DepthTexture(&map)),
                bind(3, Binding::Sampler(&sampler)),
            ],
        )
        .await?;
    let writer_layout = gpu
        .create_bind_group_layout(&[layout(1, BindingKind::Uniform)])
        .await?;
    let writer = gpu
        .create_bind_group(&writer_layout, &[light_binding])
        .await?;
    let empty_layout = gpu.create_bind_group_layout(&[]).await?;
    let empty = gpu.create_bind_group(&empty_layout, &[]).await?;
    let shader = gpu
        .create_shader(concat!(
            include_str!("../shaders/scene_shadow.wgsl"),
            include_str!("../shaders/scene_shadow_single.wgsl"),
            "\n",
            include_str!("../shaders/scene_pbr.wgsl"),
            include_str!("../shaders/scene_pbr_ambient.wgsl"),
            "\n",
            include_str!("../shaders/scene_fog.wgsl"),
            "\n",
            r"
        @vertex fn sample_vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
            return vec4f(corners[i], 0.5, 1);
        }

        @fragment fn sample_fragment(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
            let uv = array(
                vec2f(15.0 / 16.0, 0.5), vec2f(0.975, 0.5),
                vec2f(1.01, 0.5), vec2f(0.01, 0.01),
                vec2f(0.5, 0.5), vec2f(0.5, 0.5)
            )[u32(pixel.x)];
            let xy = (uv - 0.5) * vec2f(2, -2);
            let z = select(0.75, 1.01, u32(pixel.x) == 5u);
            let visible = visibility(vec3f(xy, z), vec3f(0, 1, 0), 1);
            return vec4f(visible, visible, visible, 1);
        }
        "
        ))
        .await?;
    let writer_pipeline = gpu
        .create_shadow_pipeline(ShadowPipelineDesc {
            shader: shader.clone(),
            groups: vec![writer_layout, empty_layout.clone(), empty_layout.clone()],
            vertex_entry: "sample_vertex".into(),
            vertex_buffers: vec![],
            constant_bias: 0,
            slope_bias: 0.0,
        })
        .await?;
    let reader_pipeline = gpu
        .create_render_pipeline_with_depth(
            RenderPipelineDesc {
                shader,
                groups: vec![reader_layout, empty_layout.clone(), empty_layout],
                vertex_entry: "sample_vertex".into(),
                fragment_entry: "sample_fragment".into(),
                vertex_buffers: vec![],
                target: ColorFormat::Rgba8Srgb,
            },
            DepthFormat::Depth32Float,
        )
        .await?;
    let size = [6, 1];
    let target = gpu.create_readback_target(size).await?;
    let depth = gpu.create_depth_texture(size, DepthFormat::Depth32Float)?;
    let indices = gpu.create_buffer(8, BufferKind::Index).await?;
    gpu.write_buffers(&[BufferUpload {
        buffer: &indices,
        offset: 0,
        bytes: &[0, 0, 1, 0, 2, 0, 0, 0],
    }])
    .await?;
    let batches = [IndexedBatch {
        vertices: gpu.create_buffer(4, BufferKind::Vertex).await?,
        indices,
        index_count: 3,
        material: empty.clone(),
        instances: 0..1,
    }];
    let mut frame_bytes = [0; 192];
    let light_bytes: Vec<_> = Mat4::IDENTITY
        .to_cols_array()
        .into_iter()
        .chain([1.0 / 16.0, 0.0, 0.0, 100.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    for (bytes, v) in frame_bytes[..64]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(Mat4::IDENTITY.to_cols_array())
    {
        *bytes = v.to_le_bytes();
    }
    gpu.grow_frame_uploads(272).await?;
    let image = gpu
        .capture_scene_passes_rgba8_on_submit(
            &target,
            ScenePasses {
                shadow: Some(ShadowPass {
                    pipeline: &writer_pipeline,
                    map: &map,
                    light: &writer,
                    empty: &empty,
                    upload: BufferUpload {
                        buffer: &light,
                        offset: 0,
                        bytes: &light_bytes,
                    },
                    batches: &batches,
                }),
                main: IndexedScene {
                    pipeline: &reader_pipeline,
                    frame: &reader,
                    objects: &empty,
                    depth: &depth,
                    clear: [0.0; 4],
                    frame_upload: BufferUpload {
                        buffer: &frame,
                        offset: 0,
                        bytes: &frame_bytes,
                    },
                    instance_upload: None,
                    instance_count: 1,
                    batches: &batches,
                },
            },
            || {},
        )
        .await?;
    if image.len() != 24 {
        return Err(io::Error::other("invalid visibility readback").into());
    }
    Ok(image)
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn pcf_treats_taps_on_the_upper_boundary_as_outside() -> Result<(), Box<dyn Error>> {
    let pixels =
        block_on(visibility_samples()).map_err(|error| io::Error::other(error.to_string()))?;
    let code = |x: usize| pixels[x * 4];
    // sRGB codes for 1/3, 5/9 and zero visibility.
    for (x, expected) in [(0, 156), (1, 156), (3, 197), (4, 0)] {
        assert!(
            code(x).abs_diff(expected) <= 1,
            "sample {x}: got {}",
            code(x)
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn receiver_strictly_outside_shadow_volume_is_fully_lit() -> Result<(), Box<dyn Error>> {
    let pixels =
        block_on(visibility_samples()).map_err(|error| io::Error::other(error.to_string()))?;
    // The fullscreen depth writer occludes z = 0.75 at the centre. The
    // analytic receivers outside XY and outside far depth must stay lit.
    assert_eq!((pixels[2 * 4], pixels[4 * 4], pixels[5 * 4]), (255, 0, 255));
    Ok(())
}
