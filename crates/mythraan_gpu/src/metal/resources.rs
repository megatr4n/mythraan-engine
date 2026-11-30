use crate::slots::Key;

use super::{Gpu, GpuError};

/// Identifies a buffer owned by one GPU device.
///
/// Cloning a handle does not keep its buffer usable after retirement.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BufferHandle(pub(super) Key);

/// The role for which a buffer can be bound.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferKind {
    /// Vertex input.
    Vertex,
    /// Index input.
    Index,
    /// Read-only uniform data.
    Uniform,
    /// Shader storage.
    Storage,
    /// Indirect draw or dispatch arguments.
    Indirect,
}

impl Gpu {
    /// Creates a typed buffer with the given capacity in bytes.
    ///
    /// Indirect and storage buffers require the corresponding adapter
    /// capabilities. All buffers accept uploads through the device.
    pub async fn create_buffer(
        &mut self,
        size: u64,
        kind: BufferKind,
    ) -> Result<BufferHandle, GpuError> {
        self.check_status()?;
        if size == 0 || size > self.device.limits().max_buffer_size {
            return Err(GpuError::InvalidDescriptor(
                "buffer size outside device limits",
            ));
        }
        let usage = match kind {
            BufferKind::Vertex => wgpu::BufferUsages::VERTEX,
            BufferKind::Index => wgpu::BufferUsages::INDEX,
            BufferKind::Uniform => wgpu::BufferUsages::UNIFORM,
            BufferKind::Storage if self.capabilities()?.compute => wgpu::BufferUsages::STORAGE,
            BufferKind::Storage => return Err(GpuError::Unsupported("shader storage buffers")),
            BufferKind::Indirect if self.capabilities()?.indirect_draw => {
                wgpu::BufferUsages::INDIRECT
            }
            BufferKind::Indirect => return Err(GpuError::Unsupported("indirect buffers")),
        };
        self.create_buffer_with_usage(size, usage).await
    }

    /// Maximum size of one read-only vertex storage binding.
    pub fn graphics_storage_limit(&self) -> Result<u64, GpuError> {
        self.check_status()?;
        let flags = self.adapter.get_downlevel_capabilities().flags;
        let limits = self.device.limits();
        if !flags.contains(wgpu::DownlevelFlags::VERTEX_STORAGE)
            || limits.max_storage_buffers_per_shader_stage == 0
        {
            return Err(GpuError::Unsupported("vertex storage buffers"));
        }
        Ok(limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size))
    }

    /// Creates an uploadable buffer for vertex shader storage reads.
    pub async fn create_graphics_storage_buffer(
        &mut self,
        size: u64,
    ) -> Result<BufferHandle, GpuError> {
        if size == 0 || size > self.graphics_storage_limit()? {
            return Err(GpuError::InvalidDescriptor(
                "instance storage exceeds device limits",
            ));
        }
        self.create_buffer_with_usage(size, wgpu::BufferUsages::STORAGE)
            .await
    }

    async fn create_buffer_with_usage(
        &mut self,
        size: u64,
        usage: wgpu::BufferUsages,
    ) -> Result<BufferHandle, GpuError> {
        let buffer = self
            .checked(|device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size,
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .await?;
        self.check_handle_status()?;
        Ok(BufferHandle(self.buffers.insert(buffer)))
    }

    /// Invalidates a buffer handle immediately and defers its GPU release.
    ///
    /// Polls for completion without waiting, so completed work can release
    /// retired resources even when no new submissions are made.
    pub fn destroy_buffer(&mut self, handle: &BufferHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "buffer", |gpu| &mut gpu.buffers)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        future::Future,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
        time::Duration,
    };

    use super::*;
    use crate::BufferUpload;

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn buffer_churn_drains_retirements_without_wait_idle() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let uploaded = gpu.create_buffer(4, BufferKind::Vertex).await?;
            gpu.write_buffers(&[BufferUpload {
                buffer: &uploaded,
                offset: 0,
                bytes: &[1, 2, 3, 4],
            }])
            .await?;

            // Let the backend finish without advancing the wrapper's completion frontier.
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(5)),
                })
                .map_err(|error| GpuError::Completion(error.to_string()))?;
            assert!(gpu.submissions.completed() < gpu.submissions.latest());
            // No further uploads, draws or wrapper waits.
            gpu.destroy_buffer(&uploaded)?;
            for _ in 0..32 {
                let buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;
                gpu.destroy_buffer(&buffer)?;
            }
            assert_eq!(gpu.retired_resource_count()?, 0);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter with compute"]
    fn destroying_each_resource_refreshes_completed_work() -> Result<(), GpuError> {
        use crate::{ColorFormat, ComputePipelineDesc, RenderPipelineDesc, Sampling, TextureKind};

        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let uploaded = gpu.create_buffer(4, BufferKind::Vertex).await?;
            let mut retained = Vec::new();
            for kind in [
                "buffer",
                "sampler",
                "texture",
                "bind group",
                "layout",
                "render pipeline",
                "compute pipeline",
                "shader module",
                "shader replacement",
            ] {
                let source = "
                    @compute @workgroup_size(1) fn cs() {}
                    @vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
                    @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
                let buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;
                let sampler = gpu.create_sampler(Sampling::Nearest).await?;
                let texture = gpu
                    .create_texture([1, 1], ColorFormat::Rgba8, TextureKind::Sampled)
                    .await?;
                let layout = gpu.create_bind_group_layout(&[]).await?;
                let group = gpu.create_bind_group(&layout, &[]).await?;
                let shader = gpu.create_shader(source).await?;
                let render = gpu
                    .create_render_pipeline(RenderPipelineDesc {
                        shader: shader.clone(),
                        groups: vec![],
                        vertex_entry: "vs".into(),
                        fragment_entry: "fs".into(),
                        vertex_buffers: vec![],
                        target: ColorFormat::Rgba8,
                    })
                    .await?;
                let compute = gpu
                    .create_compute_pipeline(ComputePipelineDesc {
                        shader: shader.clone(),
                        groups: vec![],
                        entry: "cs".into(),
                    })
                    .await?;
                let standalone = gpu.create_shader(source).await?;

                gpu.write_buffers(&[BufferUpload {
                    buffer: &uploaded,
                    offset: 0,
                    bytes: &[1, 2, 3, 4],
                }])
                .await?;
                gpu.device
                    .poll(wgpu::PollType::Wait {
                        submission_index: None,
                        timeout: Some(Duration::from_secs(5)),
                    })
                    .map_err(|error| GpuError::Completion(error.to_string()))?;
                assert!(gpu.submissions.completed() < gpu.submissions.latest());
                match kind {
                    "buffer" => gpu.destroy_buffer(&buffer)?,
                    "sampler" => gpu.destroy_sampler(&sampler)?,
                    "texture" => gpu.destroy_texture(&texture)?,
                    "bind group" => gpu.destroy_bind_group(&group)?,
                    "layout" => gpu.destroy_bind_group_layout(&layout)?,
                    "render pipeline" => gpu.destroy_render_pipeline(&render)?,
                    "compute pipeline" => gpu.destroy_compute_pipeline(&compute)?,
                    "shader module" => gpu.destroy_shader(&standalone)?,
                    "shader replacement" => gpu.replace_shader(&shader, source).await?,
                    _ => unreachable!(),
                }
                let count = gpu.retired_resource_count()?;
                if count != 0 {
                    retained.push((kind, count));
                }
            }
            assert!(
                retained.is_empty(),
                "idle retirements retained: {retained:?}"
            );
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn stale_sampler_destruction_collects_completed_retirements() -> Result<(), GpuError> {
        use crate::Sampling;

        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let sampler = gpu.create_sampler(Sampling::Nearest).await?;
            let buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &[1, 2, 3, 4],
            }])
            .await?;
            // Enqueue against the tracked fence without racing the GPU to
            // finish the upload before the first destroy can poll it.
            assert!(gpu.submissions.completed() < gpu.submissions.latest());
            assert!(gpu.samplers.retire(&sampler.0, gpu.submissions.latest()));
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(5)),
                })
                .map_err(|error| GpuError::Completion(error.to_string()))?;
            assert_eq!(gpu.retired_resource_count()?, 1);
            assert!(matches!(
                gpu.destroy_sampler(&sampler),
                Err(GpuError::InvalidHandle("sampler"))
            ));
            assert_eq!(gpu.retired_resource_count()?, 0);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn draw_rejects_destroyed_sampler_and_group_releases_backend_bindings() -> Result<(), GpuError>
    {
        use crate::{
            BindGroupEntry, Binding, BindingKind, BindingLayout, ColorFormat, RenderPipelineDesc,
            Sampling, SurfaceDraw, TextureKind, Visibility,
        };

        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let shader = gpu
                .create_shader(
                    "
                @group(0) @binding(0) var image: texture_2d<f32>;
                @group(0) @binding(1) var image_sampler: sampler;
                @vertex fn vs() -> @builtin(position) vec4<f32> {
                    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
                }
                @fragment fn fs() -> @location(0) vec4<f32> {
                    return textureSample(image, image_sampler, vec2<f32>(0.5));
                }",
                )
                .await?;
            let layout = gpu
                .create_bind_group_layout(&[
                    BindingLayout {
                        binding: 0,
                        kind: BindingKind::Texture,
                        visibility: Visibility::Graphics,
                    },
                    BindingLayout {
                        binding: 1,
                        kind: BindingKind::Sampler,
                        visibility: Visibility::Graphics,
                    },
                ])
                .await?;
            let pipeline = gpu
                .create_render_pipeline(RenderPipelineDesc {
                    shader,
                    groups: vec![layout.clone()],
                    vertex_entry: "vs".into(),
                    fragment_entry: "fs".into(),
                    vertex_buffers: vec![],
                    target: ColorFormat::Rgba8,
                })
                .await?;
            let texture = gpu
                .create_texture([1, 1], ColorFormat::Rgba8, TextureKind::Sampled)
                .await?;
            let sampler = gpu.create_sampler(Sampling::Linear).await?;
            let group = gpu
                .create_bind_group(
                    &layout,
                    &[
                        BindGroupEntry {
                            binding: 0,
                            resource: Binding::Texture(&texture),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: Binding::Sampler(&sampler),
                        },
                    ],
                )
                .await?;
            let target = gpu
                .create_texture([1, 1], ColorFormat::Rgba8, TextureKind::ColorTarget)
                .await?;
            let view = gpu
                .textures
                .get(&target.0)
                .unwrap()
                .create_view(&Default::default());
            let encode = |gpu: &Gpu| {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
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
                            pipeline: &pipeline,
                            vertex_buffers: &[],
                            groups: &[&group],
                            vertices: 0..3,
                        },
                    )?;
                }
                let commands = encoder.finish();
                gpu.check_status()?;
                Ok::<_, GpuError>(commands)
            };

            let serial = gpu.prepare_submission()?;
            let fence = gpu.queue.submit([encode(&gpu)?]);
            gpu.submissions.record(serial, fence);
            gpu.check_status()?;
            gpu.destroy_sampler(&sampler)?;
            let replacement = gpu.create_sampler(Sampling::Linear).await?;
            assert!(matches!(
                encode(&gpu),
                Err(GpuError::InvalidHandle("sampler"))
            ));

            let backend_groups = |gpu: &Gpu| {
                gpu.instance
                    .generate_report()
                    .unwrap()
                    .hub
                    .bind_groups
                    .num_kept_from_user
            };
            assert_eq!(backend_groups(&gpu), 1);
            gpu.destroy_bind_group(&group)?;
            gpu.wait_idle()?;
            assert_eq!(backend_groups(&gpu), 0);
            assert_eq!(gpu.retired_resource_count()?, 0);
            gpu.destroy_sampler(&replacement)
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn allocation_after_backend_destroy_reports_device_loss() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let old_buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;

            gpu.device.destroy();
            let result = gpu.create_buffer(4, BufferKind::Vertex).await;
            assert!(matches!(result, Err(GpuError::DeviceLost)), "{result:?}");
            assert!(matches!(gpu.wait_idle(), Err(GpuError::DeviceLost)));
            assert!(matches!(
                gpu.destroy_buffer(&old_buffer),
                Err(GpuError::DeviceLost)
            ));

            let mut replacement = Gpu::open_headless().await?;
            assert!(matches!(
                replacement.destroy_buffer(&old_buffer),
                Err(GpuError::InvalidHandle("buffer"))
            ));
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn destroying_our_device_latches_loss_before_the_pending_submit_is_polled()
    -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let layout = gpu.create_bind_group_layout(&[]).await?;
            let buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &[1, 2, 3, 4],
            }])
            .await?;
            assert!(gpu.submissions.completed() < gpu.submissions.latest());

            // Deliberate destruction queues the backend callback until a
            // poll sees the queue empty. Check the latch before polling.
            gpu.destroy();
            assert!(matches!(gpu.capabilities(), Err(GpuError::DeviceLost)));
            assert!(matches!(
                gpu.create_bind_group_layout(&[]).await,
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(
                gpu.create_buffer(4, BufferKind::Vertex).await,
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(
                gpu.create_bind_group(&layout, &[]).await,
                Err(GpuError::DeviceLost)
            ));
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn destroying_our_device_notifies_the_backend_observer() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let (sender, receiver) = std::sync::mpsc::channel();
            gpu.device.set_device_lost_callback(move |reason, _| {
                let _ = sender.send(reason);
            });

            gpu.destroy();
            // Poll the backend directly. The wrapper's loss latch alone
            // cannot deliver a backend destruction notification.
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(5)),
                })
                .map_err(|error| GpuError::Completion(error.to_string()))?;
            assert_eq!(
                receiver.try_recv(),
                Ok(wgpu::DeviceLostReason::Destroyed),
                "expected a backend destruction callback"
            );
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn cached_handles_and_public_operations_report_device_loss() -> Result<(), GpuError> {
        use raw_window_handle::{
            DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
        };

        struct UnavailableWindow;

        impl HasWindowHandle for UnavailableWindow {
            fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
                panic!("check device loss before accessing the window");
            }
        }

        impl HasDisplayHandle for UnavailableWindow {
            fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
                panic!("check device loss before accessing the display");
            }
        }

        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let layout = gpu.create_bind_group_layout(&[]).await?;
            let buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;
            gpu.destroy_buffer(&buffer)?;

            gpu.device.destroy();
            assert!(matches!(
                gpu.create_bind_group_layout(&[]).await,
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(gpu.capabilities(), Err(GpuError::DeviceLost)));
            assert!(matches!(
                gpu.retired_resource_count(),
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(
                gpu.create_surface(Arc::new(UnavailableWindow)),
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(
                gpu.create_buffer(0, BufferKind::Vertex).await,
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(
                gpu.write_buffers(&[BufferUpload {
                    buffer: &buffer,
                    offset: 0,
                    bytes: &[0; 4]
                }])
                .await,
                Err(GpuError::DeviceLost)
            ));
            assert!(matches!(
                gpu.create_bind_group(&layout, &[]).await,
                Err(GpuError::DeviceLost)
            ));
            Ok(())
        })
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        struct ThreadWake(thread::Thread);

        impl Wake for ThreadWake {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }

        let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(output) => return output,
                Poll::Pending => thread::park(),
            }
        }
    }
}
