use std::sync::Arc;

use mythraan_gpu::{FrameStatus, Gpu, GpuError, PresentMode, Surface, WindowHandle};

/// Per-frame outcome from the window renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameOutcome {
    /// The frame was submitted and presented.
    Presented,
    /// The drawable needs a later retry.
    Deferred,
}

/// Renders to one window surface.
pub struct Renderer {
    surface: Surface,
    gpu: Gpu,
    size: [u32; 2],
    mode: PresentMode,
}

impl Renderer {
    /// Opens a renderer using a window's physical size.
    pub async fn new(
        window: Arc<impl WindowHandle>,
        size: [u32; 2],
        mode: PresentMode,
    ) -> Result<Self, GpuError> {
        let (gpu, surface) = Gpu::open(window).await?;
        let mut renderer = Self {
            surface,
            gpu,
            size: [0; 2],
            mode,
        };
        renderer.resize(size)?;
        Ok(renderer)
    }

    /// Updates the drawable size. A zero-sized drawable stops presenting.
    pub fn resize(&mut self, size: [u32; 2]) -> Result<(), GpuError> {
        if size != self.size {
            if !size.contains(&0) {
                self.gpu.configure(&mut self.surface, size, self.mode)?;
            }
            self.size = size;
        }
        Ok(())
    }

    /// Clears and presents the next available frame.
    pub fn draw(&mut self, color: [f64; 4]) -> Result<FrameOutcome, GpuError> {
        if self.size.contains(&0) {
            return Ok(FrameOutcome::Deferred);
        }
        match self.gpu.clear(&mut self.surface, color)? {
            FrameStatus::Presented | FrameStatus::Suboptimal => Ok(FrameOutcome::Presented),
            FrameStatus::Unavailable | FrameStatus::Outdated | FrameStatus::Lost => {
                Ok(FrameOutcome::Deferred)
            }
        }
    }
}
