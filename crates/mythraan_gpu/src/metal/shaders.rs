use crate::ShaderHandle;

use super::{Gpu, GpuError};

impl Gpu {
    /// Validates WGSL and creates a shader module.
    pub async fn create_shader(&mut self, source: &str) -> Result<ShaderHandle, GpuError> {
        let shader = self.compile_shader(source).await?;
        Ok(ShaderHandle(self.shaders.insert(shader)))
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
