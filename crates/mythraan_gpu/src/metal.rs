use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::{
    BindGroupLayoutHandle, Capabilities, ComputePipelineDesc, FRAMES_IN_FLIGHT, RenderPipelineDesc,
    device_status::{DeviceStatus, DeviceStatusError},
    frame_timing::{begin_drawable_wait, measure_diagnostic_completion},
    resource_scope::DropQueue,
    slots::{Key, Slots},
    submissions::Submissions,
};

mod batches;
mod bindings;
mod compute;
mod depth;
mod indexed;
mod owned;
mod pipelines;
mod readback;
mod report;
mod resources;
mod shaders;
mod textures;
mod ui;
mod uploads;
pub use crate::error::{GpuError, PresentMode};
use batches::ScenePresentation;
pub use batches::{
    BatchEncoding, HdrComposite, IndexedBatch, IndexedScene, ScenePasses, SceneTarget, ShadowPass,
};
pub use bindings::{BindGroupEntry, BindGroupHandle, Binding};
pub use compute::ComputePipelineHandle;
pub use depth::DepthTextureHandle;
pub use indexed::{IndexedDraw, IndexedPass};
pub use owned::{ResourceScope, ScopedResource};
pub use pipelines::RenderPipelineHandle;
pub use resources::{BufferHandle, BufferKind};
pub use textures::{
    ColorSamplerDesc, SamplerAddress, SamplerHandle, Sampling, TextureHandle, TextureKind,
};
pub use ui::{SceneOverlay, UiPainter};
pub use uploads::BufferUpload;

/// An owned window that can supply safe native handles.
pub trait WindowHandle: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static {}

impl<T: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static> WindowHandle for T {}

/// Outcome of acquiring and presenting a frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameStatus {
    /// The frame was submitted and presented.
    Presented,
    /// The frame was presented and the surface needs reconfiguration.
    Suboptimal,
    /// Surface acquisition should be retried later.
    Unavailable,
    /// The surface configuration must be refreshed before retrying.
    Outdated,
    /// The surface must be recreated before retrying.
    Lost,
}

/// CPU-side durations for the three phases of a presented frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameTiming {
    /// Elapsed time preparing the submission queue and acquiring the drawable.
    pub drawable_wait: Duration,
    /// Elapsed time creating the view and encoding and finishing commands.
    pub command_preparation: Duration,
    /// Elapsed time calling submit and present.
    pub submit_present: Duration,
    /// Observed time from submit to fence completion, before resource cleanup.
    pub gpu_completion: Option<Duration>,
}

/// One triangle-list draw into a window surface.
pub struct SurfaceDraw<'a> {
    /// Validated pipeline for the surface's color format.
    pub pipeline: &'a RenderPipelineHandle,
    /// Vertex buffers in pipeline slot order.
    pub vertex_buffers: &'a [&'a BufferHandle],
    /// Bind groups in WGSL group order.
    pub groups: &'a [&'a BindGroupHandle],
    /// Contiguous vertex range to draw.
    pub vertices: std::ops::Range<u32>,
}

enum WindowDraw<'a> {
    Linear(SurfaceDraw<'a>),
    Indexed(&'a [IndexedPass<'a>]),
    Scene(
        &'a ScenePasses<'a>,
        ScenePresentation<'a>,
        &'a mut BatchEncoding,
        &'a mut dyn FnMut(),
    ),
}

/// A window surface owned independently of its window event loop.
pub struct Surface {
    inner: wgpu::Surface<'static>,
    owner: Arc<()>,
    configured: bool,
}

/// A selected adapter, device and submission queue.
pub struct Gpu {
    instance: wgpu::Instance,
    surface_owner: Arc<()>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    status: Arc<DeviceStatus>,
    submissions: Submissions<wgpu::SubmissionIndex>,
    buffers: Slots<wgpu::Buffer>,
    dropped_resources: DropQueue<ScopedResource>,
    layouts: Slots<wgpu::BindGroupLayout>,
    bind_groups: Slots<bindings::BindGroup>,
    render_pipelines: Slots<shaders::Pipeline<wgpu::RenderPipeline>>,
    compute_pipelines: Slots<shaders::Pipeline<wgpu::ComputePipeline>>,
    compute_cache: crate::cache::Cache<ComputePipelineDesc, ComputePipelineHandle>,
    render_cache:
        crate::cache::Cache<(RenderPipelineDesc, pipelines::DepthMode), RenderPipelineHandle>,
    layout_cache: crate::cache::Cache<crate::cache::LayoutKey, BindGroupLayoutHandle>,
    shaders: Slots<shaders::Shader>,
    textures: Slots<textures::ColorTexture>,
    depths: Slots<wgpu::TextureView>,
    samplers: Slots<wgpu::Sampler>,
    uploads: uploads::Uploads,
}

impl Gpu {
    /// Opens a Metal device compatible with the supplied window.
    pub async fn open(window: Arc<impl WindowHandle>) -> Result<(Self, Surface), GpuError> {
        let instance = Self::metal_instance()?;
        let surface = Self::surface(&instance, Arc::new(()), window)?;
        let gpu = Self::open_on(instance, Some(&surface)).await?;
        Ok((gpu, surface))
    }

    /// Opens a Metal device without a window or surface.
    pub async fn open_headless() -> Result<Self, GpuError> {
        Self::open_on(Self::metal_instance()?, None).await
    }

    fn metal_instance() -> Result<wgpu::Instance, GpuError> {
        if !wgpu::Instance::enabled_backend_features().contains(wgpu::Backends::METAL) {
            return Err(GpuError::NoAdapter(
                "Metal is unavailable on this build".into(),
            ));
        }
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::METAL;
        Ok(wgpu::Instance::new(descriptor))
    }

    async fn open_on(
        instance: wgpu::Instance,
        surface: Option<&Surface>,
    ) -> Result<Self, GpuError> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: surface.map(|surface| &surface.inner),
                ..Default::default()
            })
            .await
            .map_err(|error| GpuError::NoAdapter(error.to_string()))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Mythraan"),
                ..Default::default()
            })
            .await
            .map_err(|error| GpuError::Device(error.to_string()))?;
        let status = Arc::new(DeviceStatus::default());
        let lost = Arc::clone(&status);
        device.set_device_lost_callback(move |_, _| lost.mark_lost());
        let errors = Arc::clone(&status);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            errors.report_backend_error(|| error.to_string());
        }));
        let gpu = Self {
            instance,
            surface_owner: surface
                .map_or_else(|| Arc::new(()), |surface| Arc::clone(&surface.owner)),
            adapter,
            device,
            queue,
            status,
            submissions: Submissions::default(),
            buffers: Slots::default(),
            dropped_resources: DropQueue::default(),
            layouts: Slots::default(),
            bind_groups: Slots::default(),
            render_pipelines: Slots::default(),
            compute_pipelines: Slots::default(),
            compute_cache: crate::cache::Cache::default(),
            render_cache: crate::cache::Cache::default(),
            layout_cache: crate::cache::Cache::default(),
            shaders: Slots::default(),
            textures: Slots::default(),
            depths: Slots::default(),
            samplers: Slots::default(),
            uploads: uploads::Uploads::default(),
        };
        gpu.check_handle_status()?;
        Ok(gpu)
    }

    /// Returns the capabilities of the selected adapter.
    pub fn capabilities(&self) -> Result<Capabilities, GpuError> {
        self.check_status()?;
        let flags = self.adapter.get_downlevel_capabilities().flags;
        Ok(Capabilities {
            compute: flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS),
            indirect_draw: flags.contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION),
        })
    }

    /// Creates a new surface for an existing window and device.
    pub fn create_surface(&self, window: Arc<impl WindowHandle>) -> Result<Surface, GpuError> {
        self.check_status()?;
        let surface = Self::surface(&self.instance, Arc::clone(&self.surface_owner), window);
        self.check_handle_status()?;
        surface
    }

    fn surface(
        instance: &wgpu::Instance,
        owner: Arc<()>,
        window: Arc<impl WindowHandle>,
    ) -> Result<Surface, GpuError> {
        instance
            .create_surface(window)
            .map(|inner| Surface {
                inner,
                owner,
                configured: false,
            })
            .map_err(|error| GpuError::Surface(error.to_string()))
    }

    fn check_surface(&self, surface: &Surface) -> Result<(), GpuError> {
        if Arc::ptr_eq(&self.surface_owner, &surface.owner) {
            Ok(())
        } else {
            Err(GpuError::InvalidHandle("surface"))
        }
    }

    /// Configures a surface at a nonzero physical pixel size.
    pub fn configure(
        &mut self,
        surface: &mut Surface,
        [width, height]: [u32; 2],
        mode: PresentMode,
    ) -> Result<(), GpuError> {
        self.check_status()?;
        self.check_surface(surface)?;
        let maximum = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > maximum || height > maximum {
            return Err(GpuError::SurfaceExtent(width, height, maximum));
        }
        let caps = surface.inner.get_capabilities(&self.adapter);
        let present_mode = match mode {
            PresentMode::Vsync => wgpu::PresentMode::Fifo,
            PresentMode::Immediate => wgpu::PresentMode::Immediate,
        };
        if !caps.present_modes.contains(&present_mode) {
            return Err(GpuError::PresentMode(mode));
        }
        let format = preferred_surface_format(&caps.formats)?;
        surface.configured = false;
        surface.inner.configure(
            &self.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width,
                height,
                present_mode,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: Vec::new(),
                desired_maximum_frame_latency: FRAMES_IN_FLIGHT as u32,
            },
        );
        self.poll_device(wgpu::PollType::Poll)?;
        surface.configured = true;
        Ok(())
    }

    /// Clears and presents the window with a linear RGBA color.
    pub fn clear(
        &mut self,
        surface: &mut Surface,
        [r, g, b, a]: [f64; 4],
    ) -> Result<FrameStatus, GpuError> {
        self.paint::<false>(surface, [r, g, b, a], false, None)
            .map(|(status, _)| status)
    }

    /// Clears and presents, returning CPU timings when a frame was presented.
    ///
    /// When measuring completion, waits for this submission before presenting.
    /// This serializes GPU work and is only suitable for a separate diagnostic.
    pub fn clear_timed(
        &mut self,
        surface: &mut Surface,
        color: [f64; 4],
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        self.paint::<true>(surface, color, measure_completion, None)
    }

    /// Clears, draws, and presents using device-local handles.
    ///
    /// Bind group handles and their dependencies are validated when the draw
    /// command is encoded. If surface acquisition does not yield a drawable,
    /// this can return a frame status before validating those handles.
    ///
    /// Enable completion timing only in a separate diagnostic. It waits
    /// for execution before presentation.
    pub fn draw_surface(
        &mut self,
        surface: &mut Surface,
        color: [f64; 4],
        draw: SurfaceDraw<'_>,
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        self.paint::<true>(
            surface,
            color,
            measure_completion,
            Some(WindowDraw::Linear(draw)),
        )
    }

    /// Clears, renders indexed geometry with depth, and presents one frame.
    pub fn draw_indexed_surface(
        &mut self,
        surface: &mut Surface,
        color: [f64; 4],
        draw: IndexedDraw<'_>,
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        self.draw_indexed_passes(
            surface,
            &[IndexedPass {
                color: None,
                clear: color,
                draw,
            }],
            measure_completion,
        )
    }

    /// Encodes the given indexed passes in order and presents with one submission.
    ///
    /// A pass must target the frame output. At most one pass can provide a
    /// staged uniform upload, copied before any pass begins.
    pub fn draw_indexed_passes(
        &mut self,
        surface: &mut Surface,
        passes: &[IndexedPass<'_>],
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        self.paint::<true>(
            surface,
            [0.0; 4],
            measure_completion,
            Some(WindowDraw::Indexed(passes)),
        )
    }

    /// Uploads instance data, encodes one opaque pass, and presents.
    pub fn draw_indexed_scene(
        &mut self,
        surface: &mut Surface,
        scene: IndexedScene<'_>,
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_indexed_scene_on_submit(surface, scene, measure_completion, || {})
    }

    /// Presents a scene and reports acceptance of its command buffer before presentation.
    pub fn draw_indexed_scene_on_submit(
        &mut self,
        surface: &mut Surface,
        scene: IndexedScene<'_>,
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_scene_passes_on_submit(surface, scene.into(), measure_completion, on_submit)
    }

    /// Encodes the ordered shadow and opaque passes in the same submission.
    pub fn draw_scene_passes_on_submit(
        &mut self,
        surface: &mut Surface,
        scene: ScenePasses<'_>,
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_scene_with_background(surface, scene, None, measure_completion, on_submit)
    }

    /// Draws an optional fullscreen triangle before the opaque batches.
    /// Its pipeline takes the scene frame group and has no vertex buffers.
    pub fn draw_scene_with_background(
        &mut self,
        surface: &mut Surface,
        scene: ScenePasses<'_>,
        background: Option<&RenderPipelineHandle>,
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        let target = SceneTarget {
            background,
            ..SceneTarget::default()
        };
        self.draw_scene_to_target(surface, scene, target, measure_completion, on_submit)
    }

    /// Presents an opaque scene with an optional multisampled color resolve.
    pub fn draw_scene_to_target(
        &mut self,
        surface: &mut Surface,
        scene: ScenePasses<'_>,
        target: SceneTarget<'_>,
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_scene_with_ui(surface, scene, target, None, measure_completion, on_submit)
    }

    /// Presents a scene inside a viewport with an optional single-sampled UI overlay.
    pub fn draw_scene_with_ui(
        &mut self,
        surface: &mut Surface,
        scene: ScenePasses<'_>,
        target: SceneTarget<'_>,
        overlay: Option<SceneOverlay<'_>>,
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_scene_with_cascades(
            surface,
            (scene, None),
            target,
            overlay,
            measure_completion,
            on_submit,
        )
    }

    /// Presents a scene with an optional far depth writer after the near writer.
    pub fn draw_scene_with_cascades(
        &mut self,
        surface: &mut Surface,
        (scene, far_shadow): (ScenePasses<'_>, Option<ShadowPass<'_>>),
        target: SceneTarget<'_>,
        overlay: Option<SceneOverlay<'_>>,
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_scene_presentation(
            surface,
            scene,
            ScenePresentation {
                scene: target,
                overlay,
                hdr: None,
                far_shadow,
            },
            measure_completion,
            on_submit,
        )
    }

    /// Presents a viewport-sized HDR scene, tone map, and optional display-space UI.
    pub fn draw_hdr_scene(
        &mut self,
        surface: &mut Surface,
        scene: ScenePasses<'_>,
        background: Option<&RenderPipelineHandle>,
        (hdr, overlay): (HdrComposite<'_>, Option<SceneOverlay<'_>>),
        measure_completion: bool,
        on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        self.draw_scene_presentation(
            surface,
            scene,
            ScenePresentation {
                scene: SceneTarget {
                    multisampled_color: None,
                    background,
                },
                overlay,
                hdr: Some(hdr),
                far_shadow: None,
            },
            measure_completion,
            on_submit,
        )
    }

    fn draw_scene_presentation(
        &mut self,
        surface: &mut Surface,
        scene: ScenePasses<'_>,
        presentation: ScenePresentation<'_>,
        measure_completion: bool,
        mut on_submit: impl FnMut(),
    ) -> Result<(FrameStatus, Option<FrameTiming>, BatchEncoding), GpuError> {
        let mut encoding = BatchEncoding::default();
        let (status, timing) = self.paint::<true>(
            surface,
            [0.0; 4],
            measure_completion,
            Some(WindowDraw::Scene(
                &scene,
                presentation,
                &mut encoding,
                &mut on_submit,
            )),
        )?;
        Ok((status, timing, encoding))
    }

    fn paint<const TIMED: bool>(
        &mut self,
        surface: &mut Surface,
        [r, g, b, a]: [f64; 4],
        measure_completion: bool,
        draw: Option<WindowDraw<'_>>,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        self.check_status()?;
        self.check_surface(surface)?;
        if !surface.configured {
            return Err(GpuError::UnconfiguredSurface);
        }
        let (serial, acquire_start) =
            begin_drawable_wait::<TIMED, _, _>(Instant::now, || self.prepare_submission())?;
        use wgpu::CurrentSurfaceTexture as Texture;
        let (frame, status) = match surface.inner.get_current_texture() {
            Texture::Success(frame) => (frame, FrameStatus::Presented),
            Texture::Suboptimal(frame) => (frame, FrameStatus::Suboptimal),
            Texture::Timeout | Texture::Occluded => return Ok((FrameStatus::Unavailable, None)),
            Texture::Outdated => return Ok((FrameStatus::Outdated, None)),
            Texture::Lost if self.status.is_lost() => {
                return Err(GpuError::DeviceLost);
            }
            Texture::Lost => return Ok((FrameStatus::Lost, None)),
            Texture::Validation => return Err(GpuError::Acquire),
        };
        let prepare_start = TIMED.then(Instant::now);
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut on_submit = None;
        let staging = if let Some(WindowDraw::Indexed(passes)) = draw {
            self.encode_indexed_frame(&mut encoder, &view, passes, serial)?
        } else if let Some(WindowDraw::Scene(scene, target, encoding, callback)) = draw {
            on_submit = Some(callback);
            Some(self.encode_scene(&mut encoder, &view, scene, serial, encoding, target)?)
        } else {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if let Some(WindowDraw::Linear(draw)) = draw {
                self.encode_surface_draw(&mut pass, draw)?;
            }
            None
        };
        let commands = encoder.finish();
        self.check_status()?;
        if let Some(staging) = staging {
            staging.before_submit();
        }
        let submit_start = TIMED.then(Instant::now);
        let submission = self.queue.submit([commands]);
        self.submissions.record(serial, submission.clone());
        if let Some(on_submit) = on_submit {
            self.check_status()?;
            on_submit();
        }
        let completion = match submit_start.filter(|_| measure_completion) {
            Some(start) => Some(measure_diagnostic_completion(
                self,
                start,
                Instant::now,
                |gpu| gpu.wait_for_submission(submission),
                |gpu| {
                    gpu.submissions.finish_all();
                    gpu.collect_retired();
                },
            )?),
            None => None,
        };
        self.queue.present(frame);
        self.check_status()?;
        let timing = match (acquire_start, prepare_start, submit_start) {
            (Some(acquire), Some(prepare), Some(submit)) => Some(FrameTiming {
                drawable_wait: prepare.duration_since(acquire),
                command_preparation: submit.duration_since(prepare),
                submit_present: submit.elapsed().saturating_sub(
                    completion
                        .as_ref()
                        .map_or(Duration::ZERO, |timing| timing.excluded_from_cpu),
                ),
                gpu_completion: completion.map(|timing| timing.gpu_completion),
            }),
            _ => None,
        };
        Ok((status, timing))
    }
    fn encode_surface_draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        draw: SurfaceDraw<'_>,
    ) -> Result<(), GpuError> {
        if draw.vertices.start > draw.vertices.end {
            return Err(GpuError::InvalidDescriptor("surface draw outside limits"));
        }
        self.bind_draw_inputs(pass, draw.pipeline, draw.vertex_buffers, draw.groups)?;
        pass.draw(draw.vertices, 0..1);
        Ok(())
    }

    fn bind_draw_inputs(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &RenderPipelineHandle,
        vertices: &[&BufferHandle],
        groups: &[&BindGroupHandle],
    ) -> Result<(), GpuError> {
        let limits = self.device.limits();
        if vertices.len() > limits.max_vertex_buffers as usize
            || groups.len() > limits.max_bind_groups as usize
        {
            return Err(GpuError::InvalidDescriptor("surface draw outside limits"));
        }
        let pipeline = self
            .render_pipelines
            .get(&pipeline.0)
            .ok_or(GpuError::InvalidHandle("render pipeline"))?;
        pass.set_pipeline(&pipeline.inner);
        for (slot, handle) in vertices.iter().enumerate() {
            let buffer = self.buffer(handle)?;
            pass.set_vertex_buffer(slot as u32, buffer.slice(..));
        }
        for (slot, group) in groups.iter().enumerate() {
            pass.set_bind_group(slot as u32, self.bind_group(group)?, &[]);
        }
        Ok(())
    }

    async fn checked<T>(&self, operation: impl FnOnce(&wgpu::Device) -> T) -> Result<T, GpuError> {
        self.check_status()?;
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let value = operation(&self.device);
        let validation = validation.pop();
        let internal = internal.pop();
        let memory = memory.pop();
        let error = validation.await.or(internal.await).or(memory.await);
        self.check_status()?;
        match error {
            Some(error) => Err(GpuError::Backend(error.to_string())),
            None => Ok(value),
        }
    }

    fn check_status(&self) -> Result<(), GpuError> {
        self.status.check().map_err(|error| match error {
            DeviceStatusError::Lost => GpuError::DeviceLost,
            DeviceStatusError::Backend(message) => GpuError::Backend(message),
        })
    }

    fn poll_device(&self, poll: wgpu::PollType) -> Result<wgpu::PollStatus, GpuError> {
        if self.status.is_lost() {
            return Err(GpuError::DeviceLost);
        }
        let result = self.device.poll(poll);
        self.check_status()?;
        result.map_err(|error| GpuError::Completion(error.to_string()))
    }

    fn check_handle_status(&self) -> Result<(), GpuError> {
        // wgpu can defer the destruction callback until the next poll.
        self.poll_device(wgpu::PollType::Poll).map(|_| ())
    }

    /// Explicitly destroys the device and invalidates all of its resources.
    ///
    /// Further operations return `GpuError::DeviceLost` immediately, even
    /// while earlier submissions are still in flight. Repeated calls have
    /// no effect. Open a new device to create replacement resources.
    pub fn destroy(&mut self) {
        self.status.destroy(|| self.device.destroy());
    }

    /// Waits for all submitted work and collects retired resources.
    pub fn wait_idle(&mut self) -> Result<(), GpuError> {
        self.poll_device(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(5)),
        })?;
        self.submissions.finish_all();
        self.collect_retired();
        Ok(())
    }

    /// Counts retired resource objects still held by the wrapper.
    ///
    /// This snapshot includes completed objects awaiting collection. It does
    /// not poll the device or count objects still held by other GPU resources.
    pub fn retired_resource_count(&self) -> Result<usize, GpuError> {
        self.check_status()?;
        Ok(self.buffers.retired_count()
            + self.layouts.retired_count()
            + self.bind_groups.retired_count()
            + self.render_pipelines.retired_count()
            + self.compute_pipelines.retired_count()
            + self.shaders.retired_count()
            + self.textures.retired_count()
            + self.depths.retired_count()
            + self.samplers.retired_count())
    }

    fn retire_resource<T>(
        &mut self,
        handle: &Key,
        kind: &'static str,
        slots: impl FnOnce(&mut Self) -> &mut Slots<T>,
    ) -> Result<(), GpuError> {
        self.poll_submissions()?;
        let fence = self.submissions.latest();
        let retired = slots(self).retire(handle, fence);
        self.collect_retired();
        retired.then_some(()).ok_or(GpuError::InvalidHandle(kind))
    }

    fn collect_retired(&mut self) {
        self.retire_dropped_resources();
        let completed = self.submissions.completed();
        self.buffers.collect(completed);
        self.layouts.collect(completed);
        self.bind_groups.collect(completed);
        self.render_pipelines.collect(completed);
        self.compute_pipelines.collect(completed);
        self.shaders.collect(completed);
        self.textures.collect(completed);
        self.depths.collect(completed);
        self.samplers.collect(completed);
    }

    fn poll_submissions(&mut self) -> Result<(), GpuError> {
        if self.poll_device(wgpu::PollType::Poll)?.is_queue_empty() {
            self.submissions.finish_all();
        }
        Ok(())
    }

    fn prepare_submission(&mut self) -> Result<u64, GpuError> {
        self.poll_submissions()?;
        if let Some(oldest) = self.submissions.full().cloned() {
            self.wait_for_submission(oldest)?;
            self.submissions.finish_oldest();
        }
        self.collect_retired();
        self.submissions.next().ok_or(GpuError::SubmissionExhausted)
    }

    fn wait_for_submission(&self, submission: wgpu::SubmissionIndex) -> Result<(), GpuError> {
        self.poll_device(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(5)),
        })?;
        Ok(())
    }
}

fn preferred_surface_format(
    formats: &[wgpu::TextureFormat],
) -> Result<wgpu::TextureFormat, GpuError> {
    formats
        .iter()
        .copied()
        .find(wgpu::TextureFormat::is_srgb)
        .or_else(|| formats.first().copied())
        .ok_or_else(|| GpuError::Surface("adapter has no supported surface formats".into()))
}

#[cfg(test)]
#[path = "model_test/native.rs"]
mod model_native;
