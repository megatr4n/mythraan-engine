#![forbid(unsafe_code)]

//! Rendering operations built on the Mythraan GPU boundary.

mod cube;
mod cube_lighting;
mod cube_mesh;
mod cube_uniform;
mod depth_key;
#[cfg(test)]
mod golden;
#[cfg(test)]
mod graph;
mod renderer;
#[cfg(feature = "shader-hot-reload")]
mod shader_watch;
mod triangle;

pub use mythraan_gpu::{FrameTiming, GpuError, PresentMode};
pub use renderer::{FrameOutcome, Renderer};
