use wgpu::naga::{self, ShaderStage};

use crate::{ShaderHandle, shader_interface::BufferSizes};

use super::{Gpu, GpuError, pipelines::render_stages};

pub(super) struct Shader {
    pub(super) module: wgpu::ShaderModule,
    buffer_sizes: Vec<(ShaderStage, String, BufferSizes)>,
}

impl Shader {
    pub(super) fn pipeline_buffer_sizes(
        &self,
        stages: &[(ShaderStage, &str)],
    ) -> Result<BufferSizes, GpuError> {
        let mut sizes = BufferSizes::default();
        for &(stage, name) in stages {
            let (_, _, stage_sizes) = self
                .buffer_sizes
                .iter()
                .find(|(entry_stage, entry_name, _)| *entry_stage == stage && entry_name == name)
                .ok_or_else(|| GpuError::Backend(format!("missing shader entry point {name}")))?;
            sizes.include_stage(stage_sizes);
        }
        Ok(sizes)
    }
}

pub(super) struct Pipeline<T> {
    pub(super) inner: T,
    active_sizes: BufferSizes,
}

impl<T> Pipeline<T> {
    pub(super) fn new(inner: T, active_sizes: BufferSizes) -> Self {
        Self {
            inner,
            active_sizes,
        }
    }

    fn replacement(&self, module: T, sizes: BufferSizes) -> Result<Self, GpuError> {
        // The explicit layouts leave minimum buffer sizes to draw/dispatch
        // validation. Preserve the requirements of the currently active pipeline.
        if let Some(((group, binding), active, required)) = sizes.increase_over(&self.active_sizes)
        {
            return Err(GpuError::Backend(format!(
                "shader replacement increases group {group} binding {binding} minimum from {active} to {required} bytes"
            )));
        }
        Ok(Self::new(module, sizes))
    }
}

impl Gpu {
    /// Validates WGSL and creates a shader module.
    pub async fn create_shader(&mut self, source: &str) -> Result<ShaderHandle, GpuError> {
        self.check_status()?;
        let shader = self.compile_shader(source).await?;
        self.check_handle_status()?;
        Ok(ShaderHandle(self.shaders.insert(shader)))
    }

    /// Replaces WGSL and rebuilds every cached pipeline that uses the module.
    ///
    /// The shader and pipeline handles retain their identities. Compilation
    /// and validation finish before publishing any replacement. Errors leave
    /// all live resources unchanged. A replacement must fit the existing
    /// layouts. At each binding, a replacement may only keep or reduce the
    /// active pipeline's minimum buffer size. A previously unused binding
    /// has a minimum of zero. This preserves the usability of groups made
    /// after any earlier reload. Old objects retire after their last fence.
    pub async fn replace_shader(
        &mut self,
        handle: &ShaderHandle,
        source: &str,
    ) -> Result<(), GpuError> {
        self.check_status()?;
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
            let current = self
                .render_pipelines
                .get(&pipeline.0)
                .ok_or(GpuError::InvalidHandle("render pipeline"))?;
            let module = self.build_render_pipeline(desc, &shader.module).await?;
            let sizes = shader.pipeline_buffer_sizes(&render_stages(desc))?;
            render.push((pipeline.clone(), current.replacement(module, sizes)?));
        }
        let mut compute = Vec::new();
        for (desc, pipeline) in self
            .compute_cache
            .entries()
            .filter(|(desc, _)| &desc.shader == handle)
        {
            let current = self
                .compute_pipelines
                .get(&pipeline.0)
                .ok_or(GpuError::InvalidHandle("compute pipeline"))?;
            let module = self.build_compute_pipeline(desc, &shader.module).await?;
            let stages = [(ShaderStage::Compute, desc.entry.as_str())];
            let sizes = shader.pipeline_buffer_sizes(&stages)?;
            compute.push((pipeline.clone(), current.replacement(module, sizes)?));
        }
        self.check_handle_status()?;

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

    async fn compile_shader(&self, source: &str) -> Result<Shader, GpuError> {
        let module = self
            .checked(|device| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                })
            })
            .await?;
        let buffer_sizes = reflect_buffer_sizes(source)?;
        Ok(Shader {
            module,
            buffer_sizes,
        })
    }
}

fn reflect_buffer_sizes(source: &str) -> Result<Vec<(ShaderStage, String, BufferSizes)>, GpuError> {
    // wgpu validates WGSL against device capabilities first. This second pass
    // reads entry point usage and type sizes through its existing Naga frontend.
    let mut options = naga::front::wgsl::Options::new();
    options.capabilities = naga::valid::Capabilities::all();
    let module = naga::front::wgsl::Frontend::new_with_options(options)
        .parse(source)
        .map_err(|error| GpuError::Backend(error.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|error| GpuError::Backend(error.emit_to_string(source)))?;

    let mut entries = Vec::with_capacity(module.entry_points.len());
    for (index, entry) in module.entry_points.iter().enumerate() {
        let usage = info.get_entry_point(index);
        let mut buffer_sizes = BufferSizes::default();
        for (handle, global) in module.global_variables.iter() {
            if let Some(binding) = global.binding
                && !usage[handle].is_empty()
                && matches!(
                    global.space,
                    naga::AddressSpace::Uniform | naga::AddressSpace::Storage { .. }
                )
            {
                let size = module.types[global.ty]
                    .inner
                    .try_size(module.to_ctx())
                    .ok_or(GpuError::InvalidDescriptor(
                        "shader buffer type is too large",
                    ))?;
                buffer_sizes.include(binding.group, binding.binding, size);
            }
        }
        entries.push((entry.stage, entry.name.clone(), buffer_sizes));
    }
    Ok(entries)
}
