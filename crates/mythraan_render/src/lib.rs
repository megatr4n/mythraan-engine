#![forbid(unsafe_code)]

//! Rendering operations built on the Mythraan GPU boundary.

mod renderer;

pub use mythraan_gpu::{GpuError, PresentMode};
pub use renderer::{FrameOutcome, Renderer};
