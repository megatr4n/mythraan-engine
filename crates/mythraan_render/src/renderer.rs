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
}

impl Renderer {
    /// Opens a renderer using a window's physical size.
    pub async fn new(
        window: Arc<impl WindowHandle>,
        size: [u32; 2],
        mode: PresentMode,
    ) -> Result<Self, GpuError> {
        let (mut gpu, mut surface) = Gpu::open(window).await?;
        gpu.configure(&mut surface, size, mode)?;
        Ok(Self { surface, gpu })
    }

    /// Clears and presents the next available frame.
    pub fn draw(&mut self, color: [f64; 4]) -> Result<FrameOutcome, GpuError> {
        match self.gpu.clear(&mut self.surface, color)? {
            FrameStatus::Presented | FrameStatus::Suboptimal => Ok(FrameOutcome::Presented),
            FrameStatus::Unavailable | FrameStatus::Outdated | FrameStatus::Lost => {
                Ok(FrameOutcome::Deferred)
            }
        }
    }
}
