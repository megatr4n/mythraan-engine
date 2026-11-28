#![forbid(unsafe_code)]

//! GPU capabilities and backend-independent rendering choices.

#[cfg(any(feature = "metal", test))]
mod cache;
mod capabilities;
#[cfg(feature = "metal")]
mod metal;
#[cfg(any(feature = "metal", test))]
mod pipeline_desc;
#[cfg(any(feature = "metal", test))]
mod slots;
#[cfg(any(feature = "metal", test))]
mod submissions;
#[cfg(any(feature = "metal", test))]
pub use cache::{BindingKind, BindingLayout, Visibility};
pub use capabilities::{Capabilities, QualityTier};
#[cfg(feature = "metal")]
pub use metal::{
    BindGroupEntry, BindGroupHandle, Binding, BufferHandle, BufferKind, BufferUpload,
    ComputePipelineHandle, FrameStatus, FrameTiming, Gpu, GpuError, PresentMode,
    RenderPipelineHandle, SamplerHandle, Sampling, Surface, TextureHandle, TextureKind,
    WindowHandle,
};
#[cfg(any(feature = "metal", test))]
pub use pipeline_desc::{
    BindGroupLayoutHandle, ColorFormat, ComputePipelineDesc, RenderPipelineDesc, ShaderHandle,
    VertexAttribute, VertexFormat, VertexLayout,
};
#[cfg(any(feature = "metal", test))]
pub use submissions::FRAMES_IN_FLIGHT;
