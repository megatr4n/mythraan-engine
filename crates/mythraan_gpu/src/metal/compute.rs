use crate::{ComputePipelineDesc, slots::Key};

use super::{BindGroupHandle, Gpu, GpuError, shaders::Pipeline};

/// Identifies a cached compute pipeline.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ComputePipelineHandle(pub(super) Key);

impl Gpu {
    /// Returns a cached compute pipeline or creates and validates it.
    pub async fn create_compute_pipeline(
        &mut self,
        desc: ComputePipelineDesc,
    ) -> Result<ComputePipelineHandle, GpuError> {
        self.check_status()?;
        if !self.capabilities().compute {
            return Err(GpuError::Unsupported("compute shaders"));
        }
        if let Some(handle) = self.compute_cache.get(&desc) {
            return Ok(handle.clone());
        }
        let shader = self
            .shaders
            .get(&desc.shader.0)
            .ok_or(GpuError::InvalidHandle("shader"))?;
        let module = self.build_compute_pipeline(&desc, &shader.module).await?;
        let stages = [(wgpu::naga::ShaderStage::Compute, desc.entry.as_str())];
        let sizes = shader.pipeline_buffer_sizes(&stages)?;
        let handle =
            ComputePipelineHandle(self.compute_pipelines.insert(Pipeline::new(module, sizes)));
        self.compute_cache.insert(desc, handle.clone());
        Ok(handle)
    }

    /// Invalidates aliases of this cached compute pipeline and defers release.
    pub fn destroy_compute_pipeline(
        &mut self,
        handle: &ComputePipelineHandle,
    ) -> Result<(), GpuError> {
        self.check_status()?;
        if !self
            .compute_pipelines
            .retire(&handle.0, self.submissions.latest())
        {
            return Err(GpuError::InvalidHandle("compute pipeline"));
        }
        self.compute_cache.remove_value(handle);
        self.collect_retired();
        Ok(())
    }

    /// Dispatches one compute pipeline with groups in WGSL group order.
    pub fn dispatch(
        &mut self,
        pipeline: &ComputePipelineHandle,
        groups: &[&BindGroupHandle],
        workgroups: [u32; 3],
    ) -> Result<(), GpuError> {
        self.check_status()?;
        let limits = self.device.limits();
        if groups.len() > limits.max_bind_groups as usize
            || workgroups.iter().any(|&dimension| {
                dimension == 0 || dimension > limits.max_compute_workgroups_per_dimension
            })
        {
            return Err(GpuError::InvalidDescriptor(
                "compute dispatch outside device limits",
            ));
        }
        let serial = self.prepare_submission()?;
        let pipeline = self
            .compute_pipelines
            .get(&pipeline.0)
            .ok_or(GpuError::InvalidHandle("compute pipeline"))?;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline.inner);
            for (index, group) in groups.iter().enumerate() {
                let group = self
                    .bind_groups
                    .get(&group.0)
                    .ok_or(GpuError::InvalidHandle("bind group"))?;
                pass.set_bind_group(index as u32, group, &[]);
            }
            let [x, y, z] = workgroups;
            pass.dispatch_workgroups(x, y, z);
        }
        let commands = encoder.finish();
        self.check_status()?;
        let fence = self.queue.submit([commands]);
        self.submissions.record(serial, fence);
        self.check_status()
    }

    pub(super) async fn build_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc,
        shader: &wgpu::ShaderModule,
    ) -> Result<wgpu::ComputePipeline, GpuError> {
        let groups = self.pipeline_groups(&desc.groups)?;
        self.checked(|device| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                bind_group_layouts: &groups,
                ..Default::default()
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: Some(&layout),
                module: shader,
                entry_point: Some(&desc.entry),
                compilation_options: Default::default(),
                cache: None,
            })
        })
        .await
    }
}
