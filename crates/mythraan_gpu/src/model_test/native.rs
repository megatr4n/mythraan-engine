//! The Metal adapter submits real headless draws through the production
//! surface command encoder. The test controls the drawable and reads
//! slot liveness and the completion serial without polling the GPU.

use crate::{
    ColorFormat, ComputePipelineDesc, RenderPipelineDesc, ShaderHandle,
    model_test::{
        Failure, Id, Kind, Op, Reply, Snapshot, Spec, Stage, Width,
        adapter::{Adapter, Handle, Handles, block_on, layout_entries, run},
    },
};

use super::*;

struct Native {
    gpu: Gpu,
    handles: Handles,
    target: wgpu::TextureView,
}

impl Native {
    async fn new() -> Result<Self, GpuError> {
        let mut gpu = Gpu::open_headless().await?;
        assert!(gpu.capabilities()?.compute, "the trace requires compute");
        let target = gpu
            .create_texture([4, 4], ColorFormat::Rgba8, TextureKind::ColorTarget)
            .await?;
        let target = gpu
            .textures
            .get(&target.0)
            .unwrap()
            .create_view(&Default::default());
        Ok(Self {
            gpu,
            handles: Handles::default(),
            target,
        })
    }

    async fn step(&mut self, op: Op) -> Result<Option<Id>, GpuError> {
        let key = |id| self.handles.get(id).key.clone();
        match op {
            Op::Create(id, spec) => {
                let gpu = &mut self.gpu;
                let created = match spec {
                    Spec::Buffer => gpu.create_buffer(16, BufferKind::Uniform).await?.0,
                    Spec::Texture => {
                        gpu.create_texture([2, 2], ColorFormat::Rgba8, TextureKind::Sampled)
                            .await?
                            .0
                    }
                    Spec::Sampler => gpu.create_sampler(Sampling::Linear).await?.0,
                    Spec::Layout(stage) => {
                        let mut entries = layout_entries(stage);
                        if id % 2 == 0 {
                            entries.reverse();
                        }
                        gpu.create_bind_group_layout(&entries).await?.0
                    }
                    Spec::Shader(width) => gpu.create_shader(&wgsl(width)).await?.0,
                    Spec::Group {
                        layout,
                        bindings: [buffer, texture, sampler],
                    } => {
                        let buffer = BufferHandle(key(buffer));
                        let texture = TextureHandle(key(texture));
                        let sampler = SamplerHandle(key(sampler));
                        let resources = [
                            Binding::Buffer(&buffer),
                            Binding::Texture(&texture),
                            Binding::Sampler(&sampler),
                        ];
                        let entries = std::array::from_fn::<_, 3, _>(|i| BindGroupEntry {
                            binding: i as u32,
                            resource: resources[i],
                        });
                        gpu.create_bind_group(&BindGroupLayoutHandle(key(layout)), &entries)
                            .await?
                            .0
                    }
                    Spec::Pipeline {
                        stage,
                        shader,
                        layout,
                    } => {
                        let shader = ShaderHandle(key(shader));
                        let groups = vec![BindGroupLayoutHandle(key(layout))];
                        match stage {
                            Stage::Compute => {
                                gpu.create_compute_pipeline(ComputePipelineDesc {
                                    shader,
                                    groups,
                                    entry: "cs".into(),
                                })
                                .await?
                                .0
                            }
                            Stage::Render => {
                                gpu.create_render_pipeline(RenderPipelineDesc {
                                    shader,
                                    groups,
                                    vertex_entry: "vs".into(),
                                    fragment_entry: "fs".into(),
                                    vertex_buffers: vec![],
                                    target: ColorFormat::Rgba8,
                                })
                                .await?
                                .0
                            }
                        }
                    }
                };
                return Ok(Some(
                    self.handles.publish(id, Handle::new(spec.kind(), created)),
                ));
            }
            Op::Destroy(id) => {
                let handle = self.handles.get(id);
                let key = handle.key.clone();
                let gpu = &mut self.gpu;
                match handle.kind {
                    Kind::Buffer => gpu.destroy_buffer(&BufferHandle(key))?,
                    Kind::Texture => gpu.destroy_texture(&TextureHandle(key))?,
                    Kind::Sampler => gpu.destroy_sampler(&SamplerHandle(key))?,
                    Kind::Layout => gpu.destroy_bind_group_layout(&BindGroupLayoutHandle(key))?,
                    Kind::Shader => gpu.destroy_shader(&ShaderHandle(key))?,
                    Kind::Group => gpu.destroy_bind_group(&BindGroupHandle(key))?,
                    Kind::Compute => gpu.destroy_compute_pipeline(&ComputePipelineHandle(key))?,
                    Kind::Render => gpu.destroy_render_pipeline(&RenderPipelineHandle(key))?,
                }
            }
            Op::Reload(id, width) => {
                self.gpu
                    .replace_shader(&ShaderHandle(key(id)), &wgsl(width))
                    .await?
            }
            Op::Execute { pipeline, group } => {
                let group = BindGroupHandle(key(group));
                let pipeline = self.handles.get(pipeline);
                match pipeline.kind {
                    Kind::Compute => self.gpu.dispatch(
                        &ComputePipelineHandle(pipeline.key.clone()),
                        &[&group],
                        [1, 1, 1],
                    )?,
                    Kind::Render => {
                        self.draw(&RenderPipelineHandle(pipeline.key.clone()), &group)?
                    }
                    _ => unreachable!(),
                }
            }
            Op::Complete => {
                self.gpu.poll_device(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(5)),
                })?;
            }
            Op::Finish => self.gpu.wait_idle()?,
            Op::Lose => self.gpu.destroy(),
        }
        Ok(None)
    }

    fn draw(
        &mut self,
        pipeline: &RenderPipelineHandle,
        group: &BindGroupHandle,
    ) -> Result<(), GpuError> {
        let gpu = &mut self.gpu;
        gpu.check_status()?;
        let serial = gpu.prepare_submission()?;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            gpu.encode_surface_draw(
                &mut pass,
                SurfaceDraw {
                    pipeline,
                    vertex_buffers: &[],
                    groups: &[group],
                    vertices: 0..3,
                },
            )?;
        }
        let commands = encoder.finish();
        gpu.check_status()?;
        let fence = gpu.queue.submit([commands]);
        gpu.submissions.record(serial, fence);
        gpu.check_status()
    }
}

fn wgsl(width: Width) -> String {
    let (ty, read) = match width {
        Width::Scalar => ("u32", "number"),
        Width::Vector => ("vec4<u32>", "number.w"),
    };
    format!(
        r"
        @group(0) @binding(0) var<uniform> number: {ty};
        @group(0) @binding(1) var image: texture_2d<f32>;
        @group(0) @binding(2) var image_sampler: sampler;
        @compute @workgroup_size(1) fn cs() {{
            if f32({read}) < textureSampleLevel(image, image_sampler, vec2(0.5), 0.0).x {{ return; }}
        }}
        @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
            let corners = array(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(0.0, 1.0));
            return vec4(corners[i], 0.0, 1.0);
        }}
        @fragment fn fs() -> @location(0) vec4<f32> {{
            return textureSample(image, image_sampler, vec2(0.5)) + vec4(f32({read}) * 0.01);
        }}
    "
    )
}

fn classify(error: GpuError) -> Failure {
    match error {
        GpuError::InvalidHandle(kind) => Failure::Invalid(Kind::from_name(kind)),
        GpuError::ResourceInUse(kind) => Failure::InUse(Kind::from_name(kind)),
        GpuError::DeviceLost => Failure::Lost,
        GpuError::Backend(message) => {
            eprintln!("{message}");
            Failure::Backend
        }
        other => panic!("unmodeled GPU error: {other}"),
    }
}

impl Adapter for Native {
    async fn apply(&mut self, op: Op) -> Reply {
        self.step(op).await.map_err(classify)
    }

    fn snapshot(&self) -> Snapshot {
        let gpu = &self.gpu;
        let live = self.handles.live(|Handle { kind, key }| {
            !gpu.status.is_lost()
                && match kind {
                    Kind::Buffer => gpu.buffers.get(key).is_some(),
                    Kind::Texture => gpu.textures.get(key).is_some(),
                    Kind::Sampler => gpu.samplers.get(key).is_some(),
                    Kind::Layout => gpu.layouts.get(key).is_some(),
                    Kind::Shader => gpu.shaders.get(key).is_some(),
                    Kind::Group => gpu.bind_groups.get(key).is_some(),
                    Kind::Compute => gpu.compute_pipelines.get(key).is_some(),
                    Kind::Render => gpu.render_pipelines.get(key).is_some(),
                }
        });
        Snapshot {
            live,
            usable_groups: self.handles.live(|handle| {
                !gpu.status.is_lost()
                    && handle.kind == Kind::Group
                    && gpu.bind_group(&BindGroupHandle(handle.key.clone())).is_ok()
            }),
            retired: gpu.retired_resource_count().map_err(classify),
            submitted: gpu.submissions.latest(),
            completed: gpu.submissions.completed(),
        }
    }
}

#[test]
#[ignore = "requires a native Metal adapter with compute"]
fn generated_sequences_match_on_metal() -> Result<(), GpuError> {
    block_on(async {
        for seed in [0, 1, 6, 17, 67, 89, 127, 191, 521] {
            run(&mut Native::new().await?, seed, 64, true).await;
        }
        Ok(())
    })
}
