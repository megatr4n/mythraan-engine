#![forbid(unsafe_code)]
#![cfg(feature = "metal")]

//! Native tests that require a Metal adapter.

use std::{
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

use mythraan_gpu::{BufferKind, BufferUpload, ColorFormat, Gpu, GpuError, Sampling, TextureKind};

#[test]
#[ignore = "requires a native Metal adapter"]
fn creates_uploads_reuses_and_retires_resources() -> Result<(), GpuError> {
    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let buffer = gpu.create_buffer(16, BufferKind::Vertex).await?;
        let texture = gpu
            .create_texture([3, 2], ColorFormat::Rgba8, TextureKind::Sampled)
            .await?;
        let sampler = gpu.create_sampler(Sampling::Linear).await?;
        for bytes in [[1; 16], [2; 16]] {
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &bytes,
            }])
            .await?;
        }
        gpu.write_texture(&texture, &[255; 24]).await?;
        assert!(matches!(
            gpu.write_texture(&texture, &[0; 4]).await,
            Err(GpuError::InvalidDescriptor(_))
        ));
        gpu.destroy_buffer(&buffer)?;
        assert!(matches!(
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &[0; 4]
            }])
            .await,
            Err(GpuError::InvalidHandle("buffer"))
        ));
        gpu.destroy_texture(&texture)?;
        gpu.destroy_sampler(&sampler)?;
        gpu.wait_idle()
    })
}

#[test]
#[ignore = "requires a native Metal adapter with compute"]
fn validates_wgsl_caches_pipelines_and_dispatches() -> Result<(), GpuError> {
    use mythraan_gpu::{
        BindGroupEntry, Binding, BindingKind, BindingLayout, ComputePipelineDesc,
        RenderPipelineDesc, Visibility,
    };

    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        assert!(matches!(
            gpu.create_shader("invalid WGSL").await,
            Err(GpuError::Backend(_))
        ));
        let source = "@group(0) @binding(0) var<storage, read_write> output: array<u32>;\n\
             @compute @workgroup_size(1) fn run() { output[0] = 42u; }\n\
             @vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }\n\
             @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let shader = gpu.create_shader(source).await?;

        let render = RenderPipelineDesc {
            shader: shader.clone(),
            groups: vec![],
            vertex_entry: "vs".into(),
            fragment_entry: "fs".into(),
            vertex_buffers: vec![],
            target: ColorFormat::Bgra8Srgb,
        };
        let first_render = gpu.create_render_pipeline(render.clone()).await?;
        assert_eq!(
            first_render,
            gpu.create_render_pipeline(render.clone()).await?
        );
        assert!(matches!(
            gpu.destroy_shader(&shader),
            Err(GpuError::ResourceInUse("shader"))
        ));

        let entries = [BindingLayout {
            binding: 0,
            kind: BindingKind::StorageReadWrite,
            visibility: Visibility::Compute,
        }];
        let layout = gpu.create_bind_group_layout(&entries).await?;
        assert_eq!(layout, gpu.create_bind_group_layout(&entries).await?);
        let compute = ComputePipelineDesc {
            shader: shader.clone(),
            groups: vec![layout.clone()],
            entry: "run".into(),
        };
        let first_compute = gpu.create_compute_pipeline(compute.clone()).await?;
        assert_eq!(
            first_compute,
            gpu.create_compute_pipeline(compute.clone()).await?
        );
        assert!(matches!(
            gpu.destroy_bind_group_layout(&layout),
            Err(GpuError::ResourceInUse("bind group layout"))
        ));

        let output = gpu.create_buffer(4, BufferKind::Storage).await?;
        let group = gpu
            .create_bind_group(
                &layout,
                &[BindGroupEntry {
                    binding: 0,
                    resource: Binding::Buffer(&output),
                }],
            )
            .await?;
        gpu.dispatch(&first_compute, &[&group], [1, 1, 1])?;
        assert!(matches!(
            gpu.replace_shader(&shader, "invalid WGSL").await,
            Err(GpuError::Backend(_))
        ));
        let missing_compute_entry = source.replace("fn run()", "fn other()");
        assert!(matches!(
            gpu.replace_shader(&shader, &missing_compute_entry).await,
            Err(GpuError::Backend(_))
        ));
        gpu.dispatch(&first_compute, &[&group], [1, 1, 1])?;

        let updated = source.replace("42u", "43u");
        gpu.replace_shader(&shader, &updated).await?;
        assert_eq!(first_render, gpu.create_render_pipeline(render).await?);
        assert_eq!(first_compute, gpu.create_compute_pipeline(compute).await?);
        gpu.dispatch(&first_compute, &[&group], [1, 1, 1])?;
        gpu.destroy_compute_pipeline(&first_compute)?;
        gpu.destroy_render_pipeline(&first_render)?;
        gpu.destroy_shader(&shader)?;
        gpu.destroy_bind_group(&group)?;
        gpu.destroy_bind_group_layout(&layout)?;
        gpu.destroy_buffer(&output)?;
        gpu.wait_idle()
    })
}

#[test]
#[ignore = "requires a native Metal adapter with compute"]
fn rejects_larger_bindings_without_replacing_the_pipeline() -> Result<(), GpuError> {
    use mythraan_gpu::{
        BindGroupEntry, Binding, BindingKind, BindingLayout, ComputePipelineDesc, Visibility,
    };

    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let source = "@group(0) @binding(0) var<storage, read_write> output: u32;\n\
            @compute @workgroup_size(1) fn run() { output = 42u; }";
        let shader = gpu.create_shader(source).await?;
        let layout = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::StorageReadWrite,
                visibility: Visibility::Compute,
            }])
            .await?;
        let pipeline = gpu
            .create_compute_pipeline(ComputePipelineDesc {
                shader: shader.clone(),
                groups: vec![layout.clone()],
                entry: "run".into(),
            })
            .await?;
        let output = gpu.create_buffer(4, BufferKind::Storage).await?;
        let group = gpu
            .create_bind_group(
                &layout,
                &[BindGroupEntry {
                    binding: 0,
                    resource: Binding::Buffer(&output),
                }],
            )
            .await?;
        gpu.dispatch(&pipeline, &[&group], [1, 1, 1])?;

        let larger = source
            .replace("output: u32", "output: vec4<u32>")
            .replace("output = 42u", "output = vec4<u32>(42u)");
        let result = gpu.replace_shader(&shader, &larger).await;
        assert!(
            result.is_err(),
            "the new binding needs 16 bytes: {result:?}"
        );
        gpu.dispatch(&pipeline, &[&group], [1, 1, 1])?;

        for incompatible in [
            source.replace("@group(0)", "@group(1)"),
            source.replace("@binding(0)", "@binding(1)"),
            source
                .replace("var<storage, read_write>", "var<uniform>")
                .replace("output = 42u;", "let value = output;"),
            source
                .replace("read_write", "read")
                .replace("output = 42u;", "let value = output;"),
        ] {
            let valid_module = gpu.create_shader(&incompatible).await?;
            gpu.destroy_shader(&valid_module)?;
            let result = gpu.replace_shader(&shader, &incompatible).await;
            assert!(
                result.is_err(),
                "incompatible layout accepted: {incompatible}"
            );
            gpu.dispatch(&pipeline, &[&group], [1, 1, 1])?;
        }

        let unused = source.replace("output = 42u;", "");
        gpu.replace_shader(&shader, &unused).await?;
        assert!(matches!(
            gpu.replace_shader(&shader, source).await,
            Err(GpuError::Backend(detail)) if detail.contains("minimum from 0 to 4")
        ));
        gpu.dispatch(&pipeline, &[&group], [1, 1, 1])?;
        gpu.wait_idle()
    })
}

#[test]
#[ignore = "requires a native Metal adapter with compute"]
fn rejects_growth_after_a_reload_reduced_the_binding_size() -> Result<(), GpuError> {
    use mythraan_gpu::{
        BindGroupEntry, Binding, BindingKind, BindingLayout, ComputePipelineDesc, Visibility,
    };

    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let small = "@group(0) @binding(0) var<storage, read_write> output: u32;
            @compute @workgroup_size(1) fn run() { output = 42u; }";
        let large = small
            .replace("output: u32", "output: vec4<u32>")
            .replace("output = 42u", "output = vec4<u32>(42u)");
        let shader = gpu.create_shader(&large).await?;
        let layout = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::StorageReadWrite,
                visibility: Visibility::Compute,
            }])
            .await?;
        let pipeline = gpu
            .create_compute_pipeline(ComputePipelineDesc {
                shader: shader.clone(),
                groups: vec![layout.clone()],
                entry: "run".into(),
            })
            .await?;

        gpu.replace_shader(&shader, small).await?;
        let buffer = gpu.create_buffer(4, BufferKind::Storage).await?;
        let group = gpu
            .create_bind_group(
                &layout,
                &[BindGroupEntry {
                    binding: 0,
                    resource: Binding::Buffer(&buffer),
                }],
            )
            .await?;
        gpu.dispatch(&pipeline, &[&group], [1; 3])?;
        let result = gpu.replace_shader(&shader, &large).await;
        assert!(
            matches!(result, Err(GpuError::Backend(message)) if message.contains("minimum from 4 to 16"))
        );
        gpu.dispatch(&pipeline, &[&group], [1; 3])?;
        gpu.wait_idle()
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn reload_checks_buffer_sizes_for_cached_render_entry_points() -> Result<(), GpuError> {
    use mythraan_gpu::{BindingKind, BindingLayout, RenderPipelineDesc, Visibility};

    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let source = "
            @group(0) @binding(0) var<uniform> active_value: f32;
            @group(0) @binding(1) var<uniform> spare: f32;
            @vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
            @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(active_value); }
            @fragment fn other_fs() -> @location(0) vec4<f32> { return vec4<f32>(spare); }";
        let shader = gpu.create_shader(source).await?;
        let layout = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::Uniform,
                visibility: Visibility::Graphics,
            }])
            .await?;
        let descriptor = RenderPipelineDesc {
            shader: shader.clone(),
            groups: vec![layout],
            vertex_entry: "vs".into(),
            fragment_entry: "fs".into(),
            vertex_buffers: vec![],
            target: ColorFormat::Bgra8Srgb,
        };
        let pipeline = gpu.create_render_pipeline(descriptor.clone()).await?;
        let larger_spare = source
            .replace("spare: f32", "spare: vec4<f32>")
            .replace("return vec4<f32>(spare)", "return spare");
        gpu.replace_shader(&shader, &larger_spare).await?;
        let larger_active = larger_spare
            .replace("active_value: f32", "active_value: vec4<f32>")
            .replace("return vec4<f32>(active_value)", "return active_value");
        assert!(matches!(
            gpu.replace_shader(&shader, &larger_active).await,
            Err(GpuError::Backend(detail)) if detail.contains("group 0 binding 0 minimum from 4 to 16")
        ));
        assert_eq!(pipeline, gpu.create_render_pipeline(descriptor).await?);
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter with compute"]
fn dispatch_rejects_a_bind_group_after_its_buffer_slot_is_reused() -> Result<(), GpuError> {
    use mythraan_gpu::{
        BindGroupEntry, Binding, BindingKind, BindingLayout, ComputePipelineDesc, Visibility,
    };

    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let shader = gpu
            .create_shader(
                "@group(0) @binding(0) var<storage, read_write> output: u32;\n\
                 @compute @workgroup_size(1) fn run() { output = 42u; }",
            )
            .await?;
        let layout = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::StorageReadWrite,
                visibility: Visibility::Compute,
            }])
            .await?;
        let pipeline = gpu
            .create_compute_pipeline(ComputePipelineDesc {
                shader,
                groups: vec![layout.clone()],
                entry: "run".into(),
            })
            .await?;
        let buffer = gpu.create_buffer(4, BufferKind::Storage).await?;
        let entries = |buffer| {
            [BindGroupEntry {
                binding: 0,
                resource: Binding::Buffer(buffer),
            }]
        };
        let group = gpu.create_bind_group(&layout, &entries(&buffer)).await?;
        gpu.dispatch(&pipeline, &[&group], [1, 1, 1])?;
        gpu.destroy_buffer(&buffer)?;
        let replacement = gpu.create_buffer(4, BufferKind::Storage).await?;

        assert!(matches!(
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &[0; 4],
            }])
            .await,
            Err(GpuError::InvalidHandle("buffer"))
        ));
        let dispatch = gpu.dispatch(&pipeline, &[&group], [1, 1, 1]);
        assert!(
            matches!(dispatch, Err(GpuError::InvalidHandle(_))),
            "dispatch used the old buffer after destruction: {dispatch:?}"
        );

        gpu.destroy_bind_group(&group)?;
        let new_group = gpu
            .create_bind_group(&layout, &entries(&replacement))
            .await?;
        assert!(matches!(
            gpu.dispatch(&pipeline, &[&group], [1, 1, 1]),
            Err(GpuError::InvalidHandle("bind group"))
        ));
        gpu.dispatch(&pipeline, &[&new_group], [1, 1, 1])?;
        gpu.destroy_bind_group(&new_group)?;
        gpu.wait_idle()?;
        assert_eq!(gpu.retired_resource_count()?, 0);
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn unavailable_graphics_storage_reports_the_engine_capability() -> Result<(), GpuError> {
    use mythraan_gpu::{BindingKind, BindingLayout, Visibility};

    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let error = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::StorageReadWrite,
                visibility: Visibility::Graphics,
            }])
            .await
            .expect_err("the device did not enable graphics writable storage");
        assert!(
            matches!(
                error,
                GpuError::Unsupported("graphics read/write storage bindings")
            ),
            "{error:?}"
        );
        Ok(())
    })
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWake(std::thread::Thread);
    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}

#[test]
#[ignore = "requires a native Metal adapter supporting sampled depth"]
fn depth_only_writer_is_visible_to_fragment_comparisons() -> Result<(), GpuError> {
    use mythraan_gpu::{
        BindGroupEntry, Binding, BindingKind, BindingLayout, DepthFormat, IndexedBatch,
        IndexedScene, RenderPipelineDesc, ScenePasses, ShadowPass, ShadowPipelineDesc, Visibility,
    };
    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let map = gpu.create_sampled_depth([16; 2], DepthFormat::Depth32Float)?;
        let wrong_map = gpu.create_sampled_depth([32; 2], DepthFormat::Depth32Float)?;
        let sampler = gpu.create_shadow_sampler().await?;
        let entry = |binding, kind| BindingLayout {
            binding,
            kind,
            visibility: Visibility::Graphics,
        };
        let light_buffer = gpu.create_buffer(4, BufferKind::Uniform).await?;
        let uniform = BindGroupEntry {
            binding: 2,
            resource: Binding::Buffer(&light_buffer),
        };
        let writer_layout = gpu
            .create_bind_group_layout(&[entry(2, BindingKind::Uniform)])
            .await?;
        let light = gpu.create_bind_group(&writer_layout, &[uniform]).await?;
        let reader_layout = gpu
            .create_bind_group_layout(&[
                entry(0, BindingKind::DepthTexture),
                entry(1, BindingKind::ComparisonSampler),
                entry(2, BindingKind::Uniform),
            ])
            .await?;
        let empty_layout = gpu.create_bind_group_layout(&[]).await?;
        let empty = gpu.create_bind_group(&empty_layout, &[]).await?;
        let reader_group = gpu
            .create_bind_group(
                &reader_layout,
                &[
                    BindGroupEntry {
                        binding: 0,
                        resource: Binding::DepthTexture(&map),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: Binding::Sampler(&sampler),
                    },
                    uniform,
                ],
            )
            .await?;
        let shader = gpu
            .create_shader(
                r"
            @vertex fn vs(@builtin(vertex_index) i:u32) -> @builtin(position) vec4f {
                let p=array(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3)); return vec4f(p[i],0.5,1);
            }
            @group(0) @binding(0) var depth:texture_depth_2d;
            @group(0) @binding(1) var cmp:sampler_comparison;
            @fragment fn fs()->@location(0) vec4f {
                return vec4f(textureSampleCompareLevel(depth,cmp,vec2f(0.5),0.25),
                             textureSampleCompareLevel(depth,cmp,vec2f(0.5),0.75),0,1);
            }
        ",
            )
            .await?;
        let writer = gpu
            .create_shadow_pipeline(ShadowPipelineDesc {
                shader: shader.clone(),
                groups: vec![writer_layout, empty_layout.clone(), empty_layout.clone()],
                vertex_entry: "vs".into(),
                vertex_buffers: vec![],
                constant_bias: 0,
                slope_bias: 0.0,
            })
            .await?;
        let reader = gpu
            .create_render_pipeline_with_depth(
                RenderPipelineDesc {
                    shader,
                    groups: vec![reader_layout, empty_layout.clone(), empty_layout],
                    vertex_entry: "vs".into(),
                    fragment_entry: "fs".into(),
                    vertex_buffers: vec![],
                    target: ColorFormat::Rgba8Srgb,
                },
                DepthFormat::Depth32Float,
            )
            .await?;
        let target = gpu.create_readback_target([8; 2]).await?;
        let depth = gpu.create_depth_texture([8; 2], DepthFormat::Depth32Float)?;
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
        let globals = gpu.create_buffer(4, BufferKind::Uniform).await?;
        let upload = || BufferUpload {
            buffer: &globals,
            offset: 0,
            bytes: &[0; 4],
        };
        gpu.grow_frame_uploads(8).await?;
        let scene = |writer_map| ScenePasses {
            main: IndexedScene {
                pipeline: &reader,
                frame: &reader_group,
                objects: &empty,
                depth: &depth,
                clear: [0.; 4],
                frame_upload: upload(),
                instance_upload: None,
                instance_count: 1,
                batches: &batches,
            },
            shadow: Some(ShadowPass {
                pipeline: &writer,
                map: writer_map,
                light: &light,
                empty: &empty,
                upload: BufferUpload {
                    buffer: &light_buffer,
                    offset: 0,
                    bytes: &[0; 4],
                },
                batches: &batches,
            }),
        };
        let pixels = gpu
            .capture_scene_passes_rgba8_on_submit(&target, scene(&map), || {})
            .await?;
        assert_eq!(pixels, [255, 0, 0, 255].repeat(64));
        let mismatch = gpu
            .capture_scene_passes_rgba8_on_submit(&target, scene(&wrong_map), || {})
            .await;
        assert!(
            matches!(mismatch, Err(GpuError::InvalidDescriptor(_))),
            "the public scene accepted different writer and reader maps"
        );
        let [empty_elapsed, writer_elapsed] = gpu.measure_shadow_pass(&scene(&map))?;
        assert!(!empty_elapsed.is_zero() && !writer_elapsed.is_zero());
        Ok(())
    })
}
