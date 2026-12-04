#![forbid(unsafe_code)]

//! Rendering operations built on the Mythraan GPU boundary.

mod cube;
mod cube_lighting;
mod cube_mesh;
mod cube_uniform;
#[cfg(test)]
mod golden;
mod graph;
mod renderer;
pub use mythraan_gpu::{PixelRect, UiFrame, UiMesh, UiPainter, UiTextureUpdate, UiVertex};
pub mod scene;
#[cfg(feature = "shader-hot-reload")]
mod shader_watch;
pub mod shadow;
mod triangle;

pub use mythraan_gpu::{FrameTiming, GpuError, PresentMode};
pub use renderer::{FrameOutcome, Renderer};
