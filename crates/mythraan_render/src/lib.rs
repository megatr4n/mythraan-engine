#![forbid(unsafe_code)]

//! Rendering operations built on the Mythraan GPU boundary.

mod renderer;
#[cfg(feature = "shader-hot-reload")]
mod shader_watch;
mod triangle;

pub use mythraan_gpu::{FrameTiming, GpuError, PresentMode};
pub use renderer::{FrameOutcome, Renderer};
