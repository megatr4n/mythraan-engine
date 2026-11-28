#![forbid(unsafe_code)]

//! GPU capabilities and backend-independent rendering choices.

mod capabilities;
#[cfg(feature = "metal")]
mod metal;
pub use capabilities::{Capabilities, QualityTier};
#[cfg(feature = "metal")]
pub use metal::{FrameStatus, FrameTiming, Gpu, GpuError, PresentMode, Surface, WindowHandle};
