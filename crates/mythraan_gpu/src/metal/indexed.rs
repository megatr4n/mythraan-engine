use std::ops::Range;

use super::{
    BindGroupHandle, BufferHandle, BufferUpload, DepthTextureHandle, Gpu, GpuError,
    RenderPipelineHandle, TextureHandle,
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

/// One indexed color/depth pass in submission order.
pub struct IndexedPass<'a> {
    /// The frame output when absent, or a separate color attachment.
    pub color: Option<&'a TextureHandle>,
    /// Linear clear color.
    pub clear: [f64; 4],
    /// The indexed draw and its attachments.
    pub draw: IndexedDraw<'a>,
}

impl Gpu {
    pub(super) fn encode_indexed_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        passes: &[IndexedPass<'_>],
        serial: u64,
    ) -> Result<Option<&super::uploads::Staging>, GpuError> {
        let mut uniforms = passes.iter().filter_map(|pass| pass.draw.uniform.as_ref());
        let uniform = uniforms.next();
        if uniforms.next().is_some() || !passes.iter().any(|pass| pass.color.is_none()) {
            return Err(GpuError::InvalidDescriptor(
                "indexed frame needs an output pass and at most one uniform upload",
            ));
        }
        let staging = uniform
            .map(|upload| self.stage_frame_uniform(encoder, serial, upload))
            .transpose()?;
        for pass in passes {
            let [r, g, b, a] = pass.clear;
            let target = pass
                .color
                .map(|handle| self.color_attachment(handle))
                .transpose()?;
            let view = target.unwrap_or(output);
            self.encode_indexed_draw(encoder, view, wgpu::Color { r, g, b, a }, &pass.draw)?;
        }
        if let Some(staging) = staging {
            staging.schedule_remap(encoder);
        }
        Ok(staging)
    }

    pub(super) fn color_attachment(
        &self,
        handle: &TextureHandle,
    ) -> Result<&wgpu::TextureView, GpuError> {
        let texture = self
            .textures
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("texture"))?;
        texture
            .attachment
            .as_ref()
            .ok_or(GpuError::InvalidDescriptor(
                "texture is not a color attachment",
            ))
    }

    fn encode_indexed_draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        clear: wgpu::Color,
        draw: &IndexedDraw<'_>,
    ) -> Result<(), GpuError> {
        let depth = self.depth_view(draw.depth, color)?;
        let indices = self.index_buffer(draw.index_buffer, &draw.indices)?;
        let mut pass = begin_indexed_pass(encoder, color, depth, clear, None);
        self.bind_draw_inputs(&mut pass, draw.pipeline, draw.vertex_buffers, draw.groups)?;
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(draw.indices.clone(), 0, 0..1);
        Ok(())
    }

    pub(super) fn depth_view(
        &self,
        handle: &DepthTextureHandle,
        color: &wgpu::TextureView,
    ) -> Result<&wgpu::TextureView, GpuError> {
        let depth = self
            .depths
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("depth texture"))?;
        if depth.texture().size() != color.texture().size()
            || depth.texture().sample_count() != color.texture().sample_count()
        {
            return Err(GpuError::InvalidDescriptor(
                "depth and color attachment extents or sample counts differ",
            ));
        }
        Ok(depth)
    }

    pub(super) fn index_buffer(
        &self,
        handle: &BufferHandle,
        range: &Range<u32>,
    ) -> Result<&wgpu::Buffer, GpuError> {
        let buffer = self.buffer(handle)?;
        if !buffer.usage().contains(wgpu::BufferUsages::INDEX)
            || range.start > range.end
            || u64::from(range.end) * 2 > buffer.size()
        {
            return Err(GpuError::InvalidDescriptor(
                "index buffer usage or range is invalid",
            ));
        }
        Ok(buffer)
    }
}

pub(super) fn begin_indexed_pass<'encoder>(
    encoder: &'encoder mut wgpu::CommandEncoder,
    color: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    clear: wgpu::Color,
    resolve: Option<&wgpu::TextureView>,
) -> wgpu::RenderPass<'encoder> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: resolve,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: if resolve.is_some() {
                    wgpu::StoreOp::Discard
                } else {
                    wgpu::StoreOp::Store
                },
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_test::adapter::block_on;

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn hdr_color_attachment_can_be_bound_for_sampling() -> Result<(), GpuError> {
        use crate::{BindGroupEntry, Binding, BindingKind, BindingLayout, Visibility};

        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let color = gpu.create_hdr_color([16, 8]).await?;
            let view = gpu.color_attachment(&color)?;
            assert_eq!(view.texture().format(), wgpu::TextureFormat::Rgba16Float);
            assert_eq!(view.texture().sample_count(), 1);
            let layout = gpu
                .create_bind_group_layout(&[BindingLayout {
                    binding: 0,
                    kind: BindingKind::Texture,
                    visibility: Visibility::Graphics,
                }])
                .await?;
            gpu.create_bind_group(
                &layout,
                &[BindGroupEntry {
                    binding: 0,
                    resource: Binding::Texture(&color),
                }],
            )
            .await?;
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn secondary_color_view_is_cached_with_the_texture_generation() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let target = gpu.create_readback_target([16, 16]).await?;
            assert!(std::ptr::eq(
                gpu.color_attachment(&target)?,
                gpu.color_attachment(&target)?
            ));
            gpu.destroy_texture(&target)?;
            let replacement = gpu.create_readback_target([16, 16]).await?;
            assert!(gpu.color_attachment(&replacement).is_ok());
            assert!(matches!(
                gpu.color_attachment(&target),
                Err(GpuError::InvalidHandle("texture"))
            ));
            Ok(())
        })
    }
}
