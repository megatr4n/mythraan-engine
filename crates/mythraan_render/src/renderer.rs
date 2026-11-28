use std::sync::Arc;

use mythraan_gpu::{FrameStatus, FrameTiming, Gpu, GpuError, PresentMode, Surface, WindowHandle};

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
        };
        renderer.resize(size)?;
        Ok(renderer)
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
            let (status, timing) = if timed {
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
