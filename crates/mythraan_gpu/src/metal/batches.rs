use std::{
    ops::Range,
    time::{Duration, Instant},
};

use super::{
    BindGroupHandle, BufferHandle, BufferUpload, DepthTextureHandle, Gpu, GpuError,
    RenderPipelineHandle,
};

/// One indexed instanced draw in an opaque scene pass.
pub struct IndexedBatch {
    /// Geometry vertex input at slot zero.
    pub vertices: BufferHandle,
    /// Geometry indices, encoded as little-endian 16-bit values.
    pub indices: BufferHandle,
    /// Index count beginning at index zero.
    pub index_count: u32,
    /// Per-material group at slot one.
    pub material: BindGroupHandle,
    /// Instance indices in the shared storage table.
    pub instances: Range<u32>,
}

/// Draws a sequence of batches to one color and reversed-Z depth target.
pub struct IndexedScene<'a> {
    /// Pipeline shared by all the opaque batches.
    pub pipeline: &'a RenderPipelineHandle,
    /// Camera and lighting bind group at slot zero.
    pub frame: &'a BindGroupHandle,
    /// Instance storage bind group at slot two.
    pub objects: &'a BindGroupHandle,
    /// Depth attachment matching the color target.
    pub depth: &'a DepthTextureHandle,
    /// Linear RGBA clear color for the whole pass.
    pub clear: [f64; 4],
    /// Camera and light upload for this submission.
    pub frame_upload: BufferUpload<'a>,
    /// Full or partial instance upload for this submission.
    pub instance_upload: Option<BufferUpload<'a>>,
    /// Number of valid instance records for this frame.
    pub instance_count: u32,
    /// Batches in their encoded order.
    pub batches: &'a [IndexedBatch],
}

/// CPU timings recorded while encoding an indexed scene.
#[derive(Clone, Copy, Debug, Default)]
pub struct BatchEncoding {
    /// Staging writes and copy commands, included in encoding time.
    pub upload: Duration,
    /// Time staging uploads and encoding the render pass.
    pub encode: Duration,
}

impl Gpu {
    pub(super) fn encode_scene(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        scene: IndexedScene<'_>,
        serial: u64,
        timing: &mut BatchEncoding,
    ) -> Result<&super::uploads::Staging, GpuError> {
        let start = Instant::now();
        let globals = (&scene.frame_upload, wgpu::BufferUsages::UNIFORM);
        let uploads;
        let staging = if let Some(instance) = &scene.instance_upload {
            uploads = [globals, (instance, wgpu::BufferUsages::STORAGE)];
            self.stage_frame_buffers(encoder, serial, &uploads)?
        } else {
            self.stage_frame_buffers(encoder, serial, &[globals])?
        };
        timing.upload = start.elapsed();

        let depth = self.depth_view(scene.depth, color)?;
        let [r, g, b, a] = scene.clear;
        let mut pass =
            super::indexed::begin_indexed_pass(encoder, color, depth, wgpu::Color { r, g, b, a });
        if !scene.batches.is_empty() {
            let pipeline = self
                .render_pipelines
                .get(&scene.pipeline.0)
                .ok_or(GpuError::InvalidHandle("render pipeline"))?;
            pass.set_pipeline(&pipeline.inner);
            pass.set_bind_group(0, self.bind_group(scene.frame)?, &[]);
            pass.set_bind_group(2, self.bind_group(scene.objects)?, &[]);
            for batch in scene.batches {
                if batch.instances.is_empty() || batch.instances.end > scene.instance_count {
                    return Err(GpuError::InvalidDescriptor(
                        "batch outside the scene instance table",
                    ));
                }
                let vertices = self.buffer(&batch.vertices)?;
                let indices = self.index_buffer(&batch.indices, &(0..batch.index_count))?;
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.set_bind_group(1, self.bind_group(&batch.material)?, &[]);
                pass.draw_indexed(0..batch.index_count, 0, batch.instances.clone());
            }
        }
        drop(pass);
        staging.schedule_remap(encoder);
        timing.encode = start.elapsed();
        Ok(staging)
    }
}
