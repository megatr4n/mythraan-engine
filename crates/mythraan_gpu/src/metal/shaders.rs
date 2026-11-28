use crate::ShaderHandle;

use super::{Gpu, GpuError};

impl Gpu {
    /// Validates WGSL and creates a shader module.
    pub async fn create_shader(&mut self, source: &str) -> Result<ShaderHandle, GpuError> {
        let shader = self.compile_shader(source).await?;
        Ok(ShaderHandle(self.shaders.insert(shader)))
    }

    /// Replaces WGSL and rebuilds every cached pipeline that uses the module.
    ///
    /// The shader and pipeline handles retain their identities. Compilation
    /// and validation finish before publishing any replacement. Errors leave
    /// all live resources unchanged. Old objects retire after their last fence.
    pub async fn replace_shader(
        &mut self,
        handle: &ShaderHandle,
        source: &str,
    ) -> Result<(), GpuError> {
        self.shaders
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("shader"))?;
        let shader = self.compile_shader(source).await?;
        let mut render = Vec::new();
        for (desc, pipeline) in self
            .render_cache
            .entries()
            .filter(|(desc, _)| &desc.shader == handle)
        {
            self.render_pipelines
                .get(&pipeline.0)
                .ok_or(GpuError::InvalidHandle("render pipeline"))?;
            render.push((
                pipeline.clone(),
                self.build_render_pipeline(desc, &shader).await?,
            ));
        }
        let mut compute = Vec::new();
        for (desc, pipeline) in self
            .compute_cache
            .entries()
            .filter(|(desc, _)| &desc.shader == handle)
        {
            self.compute_pipelines
                .get(&pipeline.0)
                .ok_or(GpuError::InvalidHandle("compute pipeline"))?;
            compute.push((
                pipeline.clone(),
                self.build_compute_pipeline(desc, &shader).await?,
            ));
        }
        self.check_status()?;

        let fence = self.submissions.latest();
        // The live slots were checked above and this method has exclusive access.
        self.shaders.replace(&handle.0, shader, fence);
        for (pipeline, value) in render {
            self.render_pipelines.replace(&pipeline.0, value, fence);
        }
        for (pipeline, value) in compute {
            self.compute_pipelines.replace(&pipeline.0, value, fence);
        }
        self.collect_retired();
        Ok(())
    }

    /// Invalidates a shader module handle and defers GPU release.
    ///
    /// Destroy dependent pipelines before destroying their shader.
    pub fn destroy_shader(&mut self, handle: &ShaderHandle) -> Result<(), GpuError> {
        self.check_status()?;
        if self
            .render_cache
            .entries()
            .any(|(desc, _)| &desc.shader == handle)
            || self
                .compute_cache
                .entries()
                .any(|(desc, _)| &desc.shader == handle)
        {
            return Err(GpuError::ResourceInUse("shader"));
        }
        if !self.shaders.retire(&handle.0, self.submissions.latest()) {
            return Err(GpuError::InvalidHandle("shader"));
        }
        self.collect_retired();
        Ok(())
    }

    pub(super) async fn compile_shader(
        &self,
        source: &str,
    ) -> Result<wgpu::ShaderModule, GpuError> {
        self.checked(|device| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        })
        .await
    }
}
