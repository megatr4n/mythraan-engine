#![forbid(unsafe_code)]

//! GPU capabilities and backend-independent rendering choices.

mod capabilities;
#[cfg(feature = "metal")]
mod metal;
#[cfg(any(feature = "metal", test))]
mod slots;
#[cfg(any(feature = "metal", test))]
mod submissions;
pub use capabilities::{Capabilities, QualityTier};
#[cfg(feature = "metal")]
pub use metal::{
    BufferHandle, BufferKind, BufferUpload, FrameStatus, FrameTiming, Gpu, GpuError, PresentMode,
    Surface, WindowHandle,
};
#[cfg(any(feature = "metal", test))]
pub use submissions::FRAMES_IN_FLIGHT;
