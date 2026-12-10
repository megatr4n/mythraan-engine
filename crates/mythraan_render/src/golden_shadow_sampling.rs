use mythraan_gpu::SceneTarget;
use mythraan_gpu::{
    BindGroupEntry, Binding, BindingKind, BindingLayout, BufferKind, BufferUpload, ColorFormat,
    DepthFormat, Gpu, IndexedBatch, IndexedScene, RenderPipelineDesc, ScenePasses, ShadowPass,
    ShadowPipelineDesc, Visibility,
};
use mythraan_math::glam::{Mat4, Vec4};

use super::block_on;
use std::{error::Error, io};

async fn visibility_samples(cascaded: bool) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut gpu = Gpu::open_headless().await?;
    let map = gpu.create_sampled_depth([16; 2], DepthFormat::Depth32Float)?;
    let far_map = gpu.create_sampled_depth([16; 2], DepthFormat::Depth32Float)?;
    let sampler = gpu.create_shadow_sampler().await?;
    let frame = gpu.create_buffer(192, BufferKind::Uniform).await?;
    let light = gpu.create_buffer(80, BufferKind::Uniform).await?;
    let far_light = gpu.create_buffer(80, BufferKind::Uniform).await?;
    let layout = |binding, kind| BindingLayout {
        binding,
        kind,
        visibility: Visibility::Graphics,
    };
    let bind = |binding, resource| BindGroupEntry { binding, resource };
    let light_binding = bind(1, Binding::Buffer(&light));
    let mut layouts = vec![
        layout(0, BindingKind::Uniform),
        layout(1, BindingKind::Uniform),
        layout(2, BindingKind::DepthTexture),
        layout(3, BindingKind::ComparisonSampler),
    ];
    let mut entries = vec![
        bind(0, Binding::Buffer(&frame)),
        light_binding,
        bind(2, Binding::DepthTexture(&map)),
        bind(3, Binding::Sampler(&sampler)),
    ];
    if cascaded {
        layouts.extend([
            layout(8, BindingKind::Uniform),
            layout(9, BindingKind::DepthTexture),
        ]);
        entries.extend([
            bind(8, Binding::Buffer(&far_light)),
            bind(9, Binding::DepthTexture(&far_map)),
        ]);
    }
    let reader_layout = gpu.create_bind_group_layout(&layouts).await?;
    let reader = gpu.create_bind_group(&reader_layout, &entries).await?;
    let writer_layout = gpu
        .create_bind_group_layout(&[layout(1, BindingKind::Uniform)])
        .await?;
    let writer = gpu
        .create_bind_group(&writer_layout, &[light_binding])
        .await?;
    let far_writer = gpu
        .create_bind_group(&writer_layout, &[bind(1, Binding::Buffer(&far_light))])
        .await?;
    let empty_layout = gpu.create_bind_group_layout(&[]).await?;
    let empty = gpu.create_bind_group(&empty_layout, &[]).await?;
    let visibility = if cascaded {
        include_str!("../shaders/scene_shadow_cascades.wgsl")
    } else {
        include_str!("../shaders/scene_shadow_single.wgsl")
    };
    let body = if cascaded {
        r"
        @fragment fn sample_fragment(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
            let depths = array(8.0, 9.0, 9.5, 10.0, 10.5, 11.0, 23.0, 31.0);
            let y = select(0.25, -0.25, pixel.y > 1.0);
            let v = visibility(vec3f(0, y, -depths[u32(pixel.x)]), vec3f(0, 1, 0), 1);
            return vec4f(v, v, v, 1);
        }
        "
    } else {
        r"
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
    };
    let shader = gpu
        .create_shader(&format!(
            "{}\n{visibility}\n{}\n{}\n{}\n{body}\n{}",
            include_str!("../shaders/scene_shadow.wgsl"),
            include_str!("../shaders/scene_pbr.wgsl"),
            include_str!("../shaders/scene_pbr_ambient.wgsl"),
            include_str!("../shaders/scene_fog.wgsl"),
            r"
        fn sample_corner(i: u32) -> vec2f {
            let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
            return corners[i];
        }
        @vertex fn sample_vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            return vec4f(sample_corner(i), 0.5, 1);
        }
        @vertex fn sample_caster(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            return vec4f(sample_corner(i), shadow.parameters.y, 1);
        }
        "
        ))
        .await?;
    let writer_pipeline = gpu
        .create_shadow_pipeline(ShadowPipelineDesc {
            shader: shader.clone(),
            groups: vec![writer_layout, empty_layout.clone(), empty_layout.clone()],
            vertex_entry: "sample_caster".into(),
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
    let size = if cascaded { [8, 2] } else { [6, 1] };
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
    let pack = |matrix: Mat4, depth: f32, limit: f32| -> Vec<u8> {
        matrix
            .to_cols_array()
            .into_iter()
            .chain([1.0 / 16.0, depth, 0.0, limit])
            .flat_map(f32::to_le_bytes)
            .collect()
    };
    let projection = |sign: f32, depth: f32| {
        Mat4::from_cols(
            Vec4::ZERO,
            Vec4::Z * (0.72 * sign),
            Vec4::ZERO,
            Vec4::new(0.0, 0.0, depth, 1.0),
        )
    };
    let light_bytes = if cascaded {
        pack(projection(1.0, 0.5), 0.5, 11.0)
    } else {
        pack(Mat4::IDENTITY, 0.5, 100.0)
    };
    // Distinct stored depths make a near/far texture swap fail the same readback.
    let far_bytes = pack(projection(-1.0, 0.8), 0.8, 30.0);
    for (bytes, v) in frame_bytes[..64]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(Mat4::IDENTITY.to_cols_array())
    {
        *bytes = v.to_le_bytes();
    }
    gpu.grow_frame_uploads(if cascaded { 352 } else { 272 })
        .await?;
    let image = gpu
        .capture_scene_with_cascades(
            &target,
            (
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
                cascaded.then_some(ShadowPass {
                    pipeline: &writer_pipeline,
                    map: &far_map,
                    light: &far_writer,
                    empty: &empty,
                    upload: BufferUpload {
                        buffer: &far_light,
                        offset: 0,
                        bytes: &far_bytes,
                    },
                    batches: &batches,
                }),
            ),
            SceneTarget::default(),
            || {},
        )
        .await?;
    if image.len() != (size[0] * size[1] * 4) as usize {
        return Err(io::Error::other("invalid visibility readback").into());
    }
    Ok(image)
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn pcf_treats_taps_on_the_upper_boundary_as_outside() -> Result<(), Box<dyn Error>> {
    let pixels =
        block_on(visibility_samples(false)).map_err(|error| io::Error::other(error.to_string()))?;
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
        block_on(visibility_samples(false)).map_err(|error| io::Error::other(error.to_string()))?;
    // The fullscreen depth writer occludes z = 0.75 at the centre. The
    // analytic receivers outside XY and outside far depth must stay lit.
    assert_eq!((pixels[2 * 4], pixels[4 * 4], pixels[5 * 4]), (255, 0, 255));
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn cascades_blend_both_maps_and_lights_receivers_beyond_the_limit() -> Result<(), Box<dyn Error>> {
    let pixels =
        block_on(visibility_samples(true)).map_err(|error| io::Error::other(error.to_string()))?;
    // sRGB codes for smoothstep(0.25/0.5/0.75) and their complements.
    let expected: [[u8; 8]; 2] = [
        [0, 0, 110, 188, 237, 255, 255, 255],
        [255, 255, 237, 188, 110, 0, 0, 255],
    ];
    for (index, (pixel, code)) in pixels
        .chunks_exact(4)
        .zip(expected.into_iter().flatten())
        .enumerate()
    {
        assert!(
            pixel[0].abs_diff(code) <= 1,
            "sample {index}: {} versus {code}",
            pixel[0]
        );
    }
    Ok(())
}
