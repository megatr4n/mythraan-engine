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
//! as errors. A lost surface can be recreated with the same device.
//!
//! `Gpu::destroy` records loss before asking wgpu to destroy the device.
//! For external device loss, operations return `GpuError::DeviceLost`
//! from delivery of the backend's loss callback. Before it arrives, the
//! wrapper cannot detect the loss. Existing handles cannot be used with
//! the lost device or a replacement. Drop the old device, open a new one,
//! and rebuild its resources and surfaces to get new handles.
//!
//! Handle creation polls for pending loss notifications. wgpu can delay
//! a destruction notification until queued work finishes. In the pinned
//! wgpu 30.0.2, some errors from `Device::poll` panic inside wgpu, so a
//! panic-free recovery cannot be guaranteed.

#[cfg(any(feature = "metal", test))]
mod bind_group_dependencies;
#[cfg(any(feature = "metal", test))]
mod cache;
mod capabilities;
#[cfg(any(feature = "metal", test))]
mod device_status;
#[cfg(feature = "metal")]
mod error;
#[cfg(any(feature = "metal", test))]
mod frame_timing;
#[cfg(feature = "metal")]
mod metal;
#[cfg(any(feature = "metal", test))]
mod pipeline_desc;
#[cfg(any(feature = "metal", test))]
mod readback_rows;
#[cfg(any(feature = "metal", test))]
mod resource_scope;
#[cfg(any(feature = "metal", test))]
mod shader_interface;
#[cfg(any(feature = "metal", test))]
mod slots;
#[cfg(any(feature = "metal", test))]
mod submissions;
mod ui_types;
#[cfg(any(feature = "metal", test))]
pub use cache::{BindingKind, BindingLayout, Visibility};
pub use capabilities::{Capabilities, QualityTier, ShadowCapabilities};
#[cfg(feature = "metal")]
pub use metal::{
    BatchEncoding, BindGroupEntry, BindGroupHandle, Binding, BufferHandle, BufferKind,
    BufferUpload, ColorSamplerDesc, ComputePipelineHandle, DepthTextureHandle, FrameStatus,
    FrameTiming, Gpu, GpuError, HdrComposite, IndexedBatch, IndexedDraw, IndexedPass, IndexedScene,
    PresentMode, RenderPipelineHandle, ResourceScope, SamplerAddress, SamplerHandle, Sampling,
    SceneOverlay, ScenePasses, SceneTarget, ScopedResource, ShadowPass, Surface, SurfaceDraw,
    TextureHandle, TextureKind, UiPainter, WindowHandle,
};
#[cfg(any(feature = "metal", test))]
pub use pipeline_desc::{
    BindGroupLayoutHandle, ColorFormat, ComputePipelineDesc, DepthFormat, RenderPipelineDesc,
    ShaderHandle, ShadowPipelineDesc, VertexAttribute, VertexFormat, VertexLayout,
};
#[cfg(any(feature = "metal", test))]
pub use submissions::FRAMES_IN_FLIGHT;
pub use ui_types::{PixelRect, UiFrame, UiMesh, UiTextureUpdate, UiVertex};

#[cfg(test)]
mod model_test;
