use super::{
    BindGroupHandle, BindGroupLayoutHandle, BufferHandle, DepthTextureHandle, Gpu, GpuError,
    RenderPipelineHandle,
};
use crate::{ShaderHandle, resource_scope::Scope};

/// A resource whose exclusive ownership is transferred to a resource scope.
///
/// Cached resources that have other users must stay outside the scope.
pub enum ScopedResource {
    /// A buffer.
    Buffer(BufferHandle),
    /// A bind group.
    BindGroup(BindGroupHandle),
    /// A sampler owned by the scene.
    Sampler(super::SamplerHandle),
    /// A depth attachment.
    DepthTexture(DepthTextureHandle),
    /// A color attachment.
    Texture(super::TextureHandle),
    /// A shader module.
    Shader(ShaderHandle),
    /// A render pipeline.
    RenderPipeline(RenderPipelineHandle),
    /// An uncached layout.
    BindGroupLayout(BindGroupLayoutHandle),
}

/// Owns resources and queues their retirement on drop.
///
/// Track dependencies before their users. Retirement visits resources in
/// reverse order and keeps backend objects alive through the last submission.
pub struct ResourceScope(pub(super) Scope<ScopedResource>);

impl ResourceScope {
    /// Transfers ownership of a resource into the scope. Any retained handles
    /// are aliases and become invalid when the device processes the drop.
    pub fn track(&mut self, resource: ScopedResource) {
        self.0.track(resource);
    }
}

impl Gpu {
    /// Opens an empty lifetime scope tied to this device.
    pub fn resource_scope(&self) -> Result<ResourceScope, GpuError> {
        self.check_status()?;
        Ok(ResourceScope(self.dropped_resources.scope()))
    }

    /// Rejects a scope opened on a different device.
    pub fn check_resource_scope(&self, scope: &ResourceScope) -> Result<(), GpuError> {
        self.check_status()?;
        self.dropped_resources
            .owns(&scope.0)
            .then_some(())
            .ok_or(GpuError::InvalidHandle("resource scope"))
    }

    /// Counts live resource handles in device stores.
    ///
    /// Frame staging and objects already queued at a fence are separate.
    pub fn live_resource_count(&self) -> Result<usize, GpuError> {
        self.check_status()?;
        Ok(self.buffers.live_count()
            + self.layouts.live_count()
            + self.bind_groups.live_count()
            + self.render_pipelines.live_count()
            + self.compute_pipelines.live_count()
            + self.shaders.live_count()
            + self.textures.live_count()
            + self.depths.live_count()
            + self.samplers.live_count())
    }

    pub(super) fn retire_dropped_resources(&mut self) {
        let fence = self.submissions.latest();
        for scope in self.dropped_resources.take() {
            for resource in scope.into_iter().rev() {
                match resource {
                    ScopedResource::BindGroupLayout(handle) => {
                        self.layouts.retire(&handle.0, fence);
                    }
                    ScopedResource::RenderPipeline(handle) => {
                        if self.render_pipelines.retire(&handle.0, fence) {
                            self.render_cache.remove_value(&handle);
                        }
                    }
                    ScopedResource::Shader(handle) => {
                        self.shaders.retire(&handle.0, fence);
                    }
                    ScopedResource::Sampler(handle) => {
                        self.samplers.retire(&handle.0, fence);
                    }
                    ScopedResource::DepthTexture(handle) => {
                        self.depths.retire(&handle.0, fence);
                    }
                    ScopedResource::Texture(handle) => {
                        self.textures.retire(&handle.0, fence);
                    }
                    ScopedResource::BindGroup(handle) => {
                        self.bind_groups.retire(&handle.0, fence);
                    }
                    ScopedResource::Buffer(handle) => {
                        self.buffers.retire(&handle.0, fence);
                    }
                }
            }
        }
    }
}
