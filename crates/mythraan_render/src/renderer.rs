use std::sync::Arc;

use mythraan_gpu::{FrameStatus, FrameTiming, Gpu, GpuError, PresentMode, Surface, WindowHandle};

use crate::triangle::Triangle;

/// Per-frame outcome from the window renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameOutcome {
    /// The frame was submitted and presented.
    Presented,
    /// The drawable needs a later retry.
    Deferred,
    /// A lost surface was recreated and configured.
    Recreated,
}

/// Renders to one window surface.
pub struct Renderer<W> {
    surface: Option<Surface>,
    gpu: Gpu,
    window: Arc<W>,
    size: [u32; 2],
    mode: PresentMode,
    triangle: Option<Triangle>,
    #[cfg(feature = "shader-hot-reload")]
    shader_watch: Option<crate::shader_watch::ShaderWatch>,
}

impl<W: WindowHandle> Renderer<W> {
    /// Opens a renderer using a window's physical size.
    pub async fn new(window: Arc<W>, size: [u32; 2], mode: PresentMode) -> Result<Self, GpuError> {
        let (gpu, surface) = Gpu::open(Arc::clone(&window)).await?;
        let mut renderer = Self {
            surface: Some(surface),
            gpu,
            window,
            size: [0; 2],
            mode,
            triangle: None,
            #[cfg(feature = "shader-hot-reload")]
            shader_watch: None,
        };
        renderer.resize(size)?;
        Ok(renderer)
    }

    /// Opens a renderer that draws the verification triangle.
    ///
    /// A zero-sized drawable waits for the first nonzero resize before presenting.
    pub async fn new_triangle(
        window: Arc<W>,
        size: [u32; 2],
        mode: PresentMode,
    ) -> Result<Self, GpuError> {
        let mut renderer = Self::new(window, size, mode).await?;
        let surface = renderer
            .surface
            .as_ref()
            .ok_or(GpuError::UnconfiguredSurface)?;
        let format = renderer.gpu.surface_color_format(surface)?;
        renderer.triangle = Some(Triangle::new(&mut renderer.gpu, format).await?);
        Ok(renderer)
    }

    /// Replaces the triangle's shader while preserving all live handles.
    ///
    /// Errors keep the previous program active.
    pub async fn reload_triangle_shader(&mut self, source: &str) -> Result<(), GpuError> {
        let triangle = self
            .triangle
            .as_mut()
            .ok_or(GpuError::InvalidDescriptor("triangle is disabled"))?;
        triangle.reload(&mut self.gpu, source).await?;
        #[cfg(feature = "shader-hot-reload")]
        if let Some(watch) = &mut self.shader_watch {
            watch.record_applied(source);
        }
        Ok(())
    }

    /// Watches a directory for edits to `triangle.wgsl`.
    ///
    /// The current program remains active until a replacement succeeds.
    #[cfg(feature = "shader-hot-reload")]
    pub fn watch_triangle_shader(&mut self, directory: &std::path::Path) -> std::io::Result<()> {
        let triangle = self
            .triangle
            .as_ref()
            .ok_or_else(|| std::io::Error::other("triangle is disabled"))?;
        self.shader_watch = Some(crate::shader_watch::ShaderWatch::new(
            directory,
            triangle.active_source(),
        )?);
        Ok(())
    }

    /// Reads a changed shader through the renderer's virtual filesystem.
    #[cfg(feature = "shader-hot-reload")]
    pub fn poll_triangle_shader(&mut self) -> std::io::Result<Option<String>> {
        match &mut self.shader_watch {
            Some(watch) => watch.poll(),
            None => Ok(None),
        }
    }

    /// Updates the drawable size. A zero-sized drawable stops presenting.
    pub fn resize(&mut self, size: [u32; 2]) -> Result<(), GpuError> {
        if size != self.size {
            self.configure(size)?;
            self.size = size;
        }
        Ok(())
    }

    /// Clears and presents the next available frame.
    pub fn draw(&mut self, color: [f64; 4]) -> Result<FrameOutcome, GpuError> {
        self.draw_inner(color, false, false)
            .map(|(outcome, _)| outcome)
    }

    /// Clears and presents the next frame with timings for the GPU calls.
    ///
    /// Enable completion timing for a separate diagnostic because it waits
    /// for GPU execution before presentation.
    pub fn draw_timed(
        &mut self,
        color: [f64; 4],
        measure_completion: bool,
    ) -> Result<(FrameOutcome, Option<FrameTiming>), GpuError> {
        self.draw_inner(color, true, measure_completion)
    }

    fn draw_inner(
        &mut self,
        color: [f64; 4],
        timed: bool,
        measure_completion: bool,
    ) -> Result<(FrameOutcome, Option<FrameTiming>), GpuError> {
        if self.size.contains(&0) {
            return Ok((FrameOutcome::Deferred, None));
        }
        if let Some(surface) = self.surface.as_mut() {
            let (status, timing) = if let Some(triangle) = &self.triangle {
                let buffers = [triangle.vertex_buffer()];
                self.gpu.draw_surface(
                    surface,
                    color,
                    triangle.draw(&buffers),
                    measure_completion,
                )?
            } else if timed {
                self.gpu.clear_timed(surface, color, measure_completion)?
            } else {
                (self.gpu.clear(surface, color)?, None)
            };
            match status {
                FrameStatus::Presented => return Ok((FrameOutcome::Presented, timing)),
                FrameStatus::Suboptimal => {
                    self.configure(self.size)?;
                    return Ok((FrameOutcome::Presented, timing));
                }
                FrameStatus::Unavailable => return Ok((FrameOutcome::Deferred, None)),
                FrameStatus::Outdated => {
                    self.configure(self.size)?;
                    return Ok((FrameOutcome::Deferred, None));
                }
                FrameStatus::Lost => {}
            }
        }
        drop(self.surface.take());
        let mut surface = self.gpu.create_surface(Arc::clone(&self.window))?;
        self.gpu.configure(&mut surface, self.size, self.mode)?;
        self.surface = Some(surface);
        Ok((FrameOutcome::Recreated, None))
    }

    fn configure(&mut self, size: [u32; 2]) -> Result<(), GpuError> {
        if let Some(surface) = self.surface.as_mut().filter(|_| !size.contains(&0)) {
            self.gpu.configure(surface, size, self.mode)?;
        }
        Ok(())
    }
}
