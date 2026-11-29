#![forbid(unsafe_code)]

//! Backend-neutral GPU resources, commands, and presentation.
//!
//! # Ownership and lifetime
//!
//! Handles identify a resource slot, its generation, and its owning device
//! store. Cloning a handle does not create a new resource or extend its
//! usability after destruction. Cache hits return aliases to the same
//! handle. Destroying that handle invalidates every alias immediately.
//! Underlying objects are released once their last possible submission
//! completes. Live pipelines retain their shader and layout dependencies.
//!
//! # Submissions and threads
//!
//! Operations that change GPU state use exclusive access to `Gpu`.
//! Native window creation and surface operations should run on the window's
//! event thread. Device callbacks may run on another thread. They publish
//! completion or error state without accessing the caller's handles.
//! The two-submission limit bounds queueing. A saturated queue waits on
//! its oldest fence, which caps queue latency and can limit throughput.
//!
//! # Failure and recovery
//!
//! GPU validation, unsupported capabilities and stale handles are reported
//! as errors. A lost surface can be recreated with the same device. After
//! device loss, open a new `Gpu` and rebuild all resources. Handles from the
//! prior device are invalid on the replacement.

#[cfg(any(feature = "metal", test))]
mod bind_group_dependencies;
#[cfg(any(feature = "metal", test))]
mod cache;
mod capabilities;
#[cfg(any(feature = "metal", test))]
mod device_status;
#[cfg(feature = "metal")]
mod metal;
#[cfg(any(feature = "metal", test))]
mod pipeline_desc;
#[cfg(any(feature = "metal", test))]
mod shader_interface;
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
    RenderPipelineHandle, SamplerHandle, Sampling, Surface, SurfaceDraw, TextureHandle,
    TextureKind, WindowHandle,
};
#[cfg(any(feature = "metal", test))]
pub use pipeline_desc::{
    BindGroupLayoutHandle, ColorFormat, ComputePipelineDesc, RenderPipelineDesc, ShaderHandle,
    VertexAttribute, VertexFormat, VertexLayout,
};
#[cfg(any(feature = "metal", test))]
pub use submissions::FRAMES_IN_FLIGHT;
