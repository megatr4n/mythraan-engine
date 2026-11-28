#![forbid(unsafe_code)]

//! Rendering operations built on the Mythraan GPU boundary.

mod renderer;
mod triangle;

pub use mythraan_gpu::{FrameTiming, GpuError, PresentMode};
pub use renderer::{FrameOutcome, Renderer};
