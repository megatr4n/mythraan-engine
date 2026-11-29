use std::ops::Range;

use super::{
    BindGroupHandle, BufferHandle, BufferUpload, DepthTextureHandle, Gpu, GpuError,
    RenderPipelineHandle,
};

/// A single triangle-list draw with a 16-bit index buffer and reversed-Z depth.
pub struct IndexedDraw<'a> {
    /// Pipeline compiled with the depth attachment's format.
    pub pipeline: &'a RenderPipelineHandle,
    /// Vertex buffers in pipeline slot order.
    pub vertex_buffers: &'a [&'a BufferHandle],
    /// Bind groups in WGSL group order.
    pub groups: &'a [&'a BindGroupHandle],
    /// Buffer containing contiguous 16-bit indices.
    pub index_buffer: &'a BufferHandle,
    /// Range of index elements to draw.
    pub indices: Range<u32>,
    /// Single-sampled attachment matching the color target's extent.
    pub depth: &'a DepthTextureHandle,
    /// Optional matrix data copied into a reserved uniform before the draw.
    pub uniform: Option<BufferUpload<'a>>,
}

impl Gpu {
    pub(super) fn encode_indexed_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        clear: wgpu::Color,
        draw: IndexedDraw<'_>,
        serial: u64,
    ) -> Result<Option<&super::uploads::Staging>, GpuError> {
        let staging = draw
            .uniform
            .as_ref()
            .map(|upload| self.stage_frame_uniform(encoder, serial, upload))
            .transpose()?;
        self.encode_indexed_draw(encoder, color, clear, draw)?;
        if let Some(staging) = staging {
            staging.schedule_remap(encoder);
        }
        Ok(staging)
    }

    pub(super) fn encode_indexed_draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        clear: wgpu::Color,
        draw: IndexedDraw<'_>,
    ) -> Result<(), GpuError> {
        let depth = self
            .depths
            .get(&draw.depth.0)
            .ok_or(GpuError::InvalidHandle("depth texture"))?;
        if depth.texture().size() != color.texture().size()
            || depth.texture().sample_count() != color.texture().sample_count()
        {
            return Err(GpuError::InvalidDescriptor(
                "depth and color attachment extents or sample counts differ",
            ));
        }
        let indices = self.buffer(draw.index_buffer)?;
        if !indices.usage().contains(wgpu::BufferUsages::INDEX)
            || draw.indices.start > draw.indices.end
            || u64::from(draw.indices.end) * 2 > indices.size()
        {
            return Err(GpuError::InvalidDescriptor(
                "index buffer usage or range is invalid",
            ));
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        self.bind_draw_inputs(&mut pass, draw.pipeline, draw.vertex_buffers, draw.groups)?;
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(draw.indices, 0, 0..1);
        Ok(())
    }
}
