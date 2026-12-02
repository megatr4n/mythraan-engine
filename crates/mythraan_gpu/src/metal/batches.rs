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

/// Depth-only pass writing a directional shadow map before the opaque pass.
pub struct ShadowPass<'a> {
    /// Vertex-only, forward-depth pipeline.
    pub pipeline: &'a RenderPipelineHandle,
    /// Writable single-sampled depth map.
    pub map: &'a DepthTextureHandle,
    /// Light projection group at index zero.
    pub light: &'a BindGroupHandle,
    /// Empty group at index one to preserve the instance storage slot.
    pub empty: &'a BindGroupHandle,
    /// Projection data for this frame.
    pub upload: BufferUpload<'a>,
    /// Caster ranges in the same instance storage as Main.
    pub batches: &'a [IndexedBatch],
}

/// Ordered depth writer (optional) and opaque reader.
pub struct ScenePasses<'a> {
    /// Optional directional shadow writer.
    pub shadow: Option<ShadowPass<'a>>,
    /// Pass producing the frame color.
    pub main: IndexedScene<'a>,
}

impl<'a> From<IndexedScene<'a>> for ScenePasses<'a> {
    fn from(main: IndexedScene<'a>) -> Self {
        Self { shadow: None, main }
    }
}

/// CPU timings recorded while encoding an indexed scene.
#[derive(Clone, Copy, Debug, Default)]
pub struct BatchEncoding {
    /// Staging writes and copy commands, included in encoding time.
    pub upload: Duration,
    /// Time staging uploads and encoding the render pass.
    pub encode: Duration,
    /// CPU time encoding the optional shadow writer.
    pub shadow_encode: Duration,
}

impl Gpu {
    pub(super) fn encode_scene(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        passes: &ScenePasses<'_>,
        serial: u64,
        timing: &mut BatchEncoding,
    ) -> Result<&super::uploads::Staging, GpuError> {
        let start = Instant::now();
        let scene = &passes.main;
        let uniform = wgpu::BufferUsages::UNIFORM;
        let globals = (&scene.frame_upload, uniform);
        let instance = scene
            .instance_upload
            .as_ref()
            .map(|u| (u, wgpu::BufferUsages::STORAGE));
        let light = passes.shadow.as_ref().map(|pass| (&pass.upload, uniform));
        let staging = match (light, instance) {
            (Some(l), Some(i)) => self.stage_frame_buffers(encoder, serial, &[globals, l, i])?,
            (Some(l), None) => self.stage_frame_buffers(encoder, serial, &[globals, l])?,
            (None, Some(i)) => self.stage_frame_buffers(encoder, serial, &[globals, i])?,
            (None, None) => self.stage_frame_buffers(encoder, serial, &[globals])?,
        };
        timing.upload = start.elapsed();
        if let Some(shadow) = &passes.shadow {
            let started = Instant::now();
            let view = self
                .depths
                .get(&shadow.map.0)
                .ok_or(GpuError::InvalidHandle("depth texture"))?;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Directional shadow"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            self.draw_batches(
                &mut pass,
                shadow.pipeline,
                shadow.light,
                scene,
                shadow.batches,
                Some(shadow.empty),
            )?;
            drop(pass);
            timing.shadow_encode = started.elapsed();
        }

        let depth = self.depth_view(scene.depth, color)?;
        let [r, g, b, a] = scene.clear;
        let mut pass =
            super::indexed::begin_indexed_pass(encoder, color, depth, wgpu::Color { r, g, b, a });
        self.draw_batches(
            &mut pass,
            scene.pipeline,
            scene.frame,
            scene,
            scene.batches,
            None,
        )?;
        drop(pass);
        staging.schedule_remap(encoder);
        timing.encode = start.elapsed();
        Ok(staging)
    }

    fn draw_batches(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &RenderPipelineHandle,
        frame: &BindGroupHandle,
        scene: &IndexedScene<'_>,
        batches: &[IndexedBatch],
        override_material: Option<&BindGroupHandle>,
    ) -> Result<(), GpuError> {
        if !batches.is_empty() {
            let pipeline = self
                .render_pipelines
                .get(&pipeline.0)
                .ok_or(GpuError::InvalidHandle("render pipeline"))?;
            pass.set_pipeline(&pipeline.inner);
            pass.set_bind_group(0, self.bind_group(frame)?, &[]);
            pass.set_bind_group(2, self.bind_group(scene.objects)?, &[]);
            for batch in batches {
                if batch.instances.is_empty() || batch.instances.end > scene.instance_count {
                    return Err(GpuError::InvalidDescriptor(
                        "batch outside the scene instance table",
                    ));
                }
                let vertices = self.buffer(&batch.vertices)?;
                let indices = self.index_buffer(&batch.indices, &(0..batch.index_count))?;
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.set_bind_group(
                    1,
                    self.bind_group(override_material.unwrap_or(&batch.material))?,
                    &[],
                );
                pass.draw_indexed(0..batch.index_count, 0, batch.instances.clone());
            }
        }
        Ok(())
    }
}
