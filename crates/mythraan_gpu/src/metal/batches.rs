use std::{
    ops::Range,
    time::{Duration, Instant},
};

use crate::bind_group_dependencies::BoundResource;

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

/// Optional attachments and environment for the opaque scene pass.
#[derive(Clone, Copy, Default)]
pub struct SceneTarget<'a> {
    /// Four-sample color attachment resolved into the single-sample frame output.
    pub multisampled_color: Option<&'a super::TextureHandle>,
    /// Fullscreen pipeline taking the scene frame group and no vertex buffers.
    pub background: Option<&'a RenderPipelineHandle>,
}

/// Viewport-sized linear scene color and its presentation draw.
pub struct HdrComposite<'a> {
    /// Single-sample RGBA16Float attachment shared by the scene writer and reader.
    pub color: &'a super::TextureHandle,
    /// Destination rectangle in display pixels.
    pub viewport: crate::PixelRect,
    /// Fullscreen triangle pipeline built for the display format.
    pub pipeline: &'a RenderPipelineHandle,
    /// Group containing the exact texture written by the scene.
    pub source: &'a BindGroupHandle,
}

pub(super) struct ScenePresentation<'a> {
    pub scene: SceneTarget<'a>,
    pub overlay: Option<super::SceneOverlay<'a>>,
    pub far_shadow: Option<ShadowPass<'a>>,
    pub hdr: Option<HdrComposite<'a>>,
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
    /// CPU time encoding the far writer, when cascades are enabled.
    pub far_shadow_encode: Duration,
}

impl Gpu {
    pub(super) fn encode_scene(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        passes: &ScenePasses<'_>,
        serial: u64,
        timing: &mut BatchEncoding,
        ScenePresentation {
            scene: target,
            overlay,
            far_shadow,
            hdr,
        }: ScenePresentation<'_>,
    ) -> Result<&super::uploads::Staging, GpuError> {
        let start = Instant::now();
        let scene = &passes.main;
        let msaa = target
            .multisampled_color
            .map(|handle| self.color_attachment(handle))
            .transpose()?;
        if let Some(color) = msaa
            && (color.texture().sample_count() != 4
                || output.texture().sample_count() != 1
                || color.texture().size() != output.texture().size()
                || color.texture().format() != output.texture().format())
        {
            return Err(GpuError::InvalidDescriptor(
                "incompatible scene resolve attachments",
            ));
        }
        let display = output.texture();
        let display_size = [display.width(), display.height()];
        let color = if let Some(hdr) = &hdr {
            let view = self.color_attachment(hdr.color)?;
            let source = view.texture();
            if msaa.is_some()
                || !hdr.viewport.fits(display_size)
                || overlay
                    .as_ref()
                    .is_some_and(|ui| ui.viewport != hdr.viewport)
                || hdr.viewport.size != [source.width(), source.height()]
                || source.format() != wgpu::TextureFormat::Rgba16Float
                || source.sample_count() != 1
                || display.sample_count() != 1
                || !display.format().is_srgb()
                || !matches!(self.group_resources(hdr.source)?, [BoundResource::Texture(key)] if key == &hdr.color.0)
            {
                return Err(GpuError::InvalidDescriptor(
                    "incompatible HDR scene and composite",
                ));
            }
            view
        } else {
            msaa.unwrap_or(output)
        };
        let depth = self.depth_view(scene.depth, color)?;
        if let Some(ui) = &overlay {
            ui.painter.validate_target(
                self,
                ui.viewport,
                display_size,
                if hdr.is_some() {
                    display
                } else {
                    color.texture()
                },
            )?;
        }
        let shadows = [passes.shadow.as_ref(), far_shadow.as_ref()];
        self.validate_shadow_maps(shadows, scene)?;
        let uniform = wgpu::BufferUsages::UNIFORM;
        let globals = (&scene.frame_upload, uniform);
        let mut uploads = [globals; 4];
        let source_uploads = shadows
            .into_iter()
            .flatten()
            .map(|pass| (&pass.upload, uniform))
            .chain(
                scene
                    .instance_upload
                    .as_ref()
                    .map(|u| (u, wgpu::BufferUsages::STORAGE)),
            );
        let mut count = 1;
        for upload in source_uploads {
            uploads[count] = upload;
            count += 1;
        }
        let staging = self.stage_frame_buffers(encoder, serial, &uploads[..count])?;
        timing.upload = start.elapsed();
        for (shadow, elapsed) in shadows
            .into_iter()
            .zip([&mut timing.shadow_encode, &mut timing.far_shadow_encode])
        {
            if let Some(shadow) = shadow {
                let started = Instant::now();
                self.encode_shadow(encoder, shadow, scene)?;
                *elapsed = started.elapsed();
            }
        }

        let [r, g, b, a] = scene.clear;
        let mut pass = super::indexed::begin_indexed_pass(
            encoder,
            color,
            depth,
            wgpu::Color { r, g, b, a },
            msaa.map(|_| output),
        );
        if let Some(ui) = overlay.as_ref().filter(|_| hdr.is_none()) {
            set_viewport(&mut pass, ui.viewport);
        }
        if let Some(pipeline) = target.background {
            self.encode_surface_draw(
                &mut pass,
                super::SurfaceDraw {
                    pipeline,
                    groups: &[scene.frame],
                    vertex_buffers: &[],
                    vertices: 0..3,
                },
            )?;
        }
        self.draw_batches(
            &mut pass,
            scene.pipeline,
            scene.frame,
            scene,
            scene.batches,
            None,
        )?;
        if let Some(ui) = overlay.as_ref().filter(|_| hdr.is_none()) {
            ui.painter.encode(&mut pass, display_size);
        }
        drop(pass);
        if let Some(hdr) = hdr {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            set_viewport(&mut pass, hdr.viewport);
            self.encode_surface_draw(
                &mut pass,
                super::SurfaceDraw {
                    pipeline: hdr.pipeline,
                    groups: &[hdr.source],
                    vertex_buffers: &[],
                    vertices: 0..3,
                },
            )?;
            if let Some(ui) = &overlay {
                set_viewport(
                    &mut pass,
                    crate::PixelRect {
                        origin: [0, 0],
                        size: display_size,
                    },
                );
                ui.painter.encode(&mut pass, display_size);
            }
        }
        staging.schedule_remap(encoder);
        timing.encode = start.elapsed();
        Ok(staging)
    }

    fn validate_shadow_maps(
        &self,
        [near, far]: [Option<&ShadowPass<'_>>; 2],
        scene: &IndexedScene<'_>,
    ) -> Result<(), GpuError> {
        let Some(near) = near else {
            return if far.is_some() {
                Err(GpuError::InvalidDescriptor(
                    "far shadow requires a near writer",
                ))
            } else {
                Ok(())
            };
        };
        let reader = self.group_resources(scene.frame)?;
        let maps = reader.iter().filter_map(|resource| match resource {
            BoundResource::DepthTexture(map) => Some(map),
            _ => None,
        });
        // Identical live views have identical size, format and sample count.
        if far.is_some_and(|far| near.map.0 == far.map.0)
            || !maps.eq(std::iter::once(&near.map.0).chain(far.map(|pass| &pass.map.0)))
        {
            return Err(GpuError::InvalidDescriptor(
                "shadow writers and reader must use the same maps in order",
            ));
        }
        let bound_buffer = |resources: &[BoundResource], buffer: &BufferHandle| {
            resources
                .iter()
                .any(|resource| matches!(resource, BoundResource::Buffer(key) if *key == buffer.0))
        };
        for shadow in std::iter::once(near).chain(far) {
            if !bound_buffer(reader, shadow.upload.buffer)
                || !bound_buffer(self.group_resources(shadow.light)?, shadow.upload.buffer)
            {
                return Err(GpuError::InvalidDescriptor(
                    "shadow light upload does not match both passes",
                ));
            }
        }
        if let Some(upload) = &scene.instance_upload
            && !bound_buffer(self.group_resources(scene.objects)?, upload.buffer)
        {
            return Err(GpuError::InvalidDescriptor(
                "instance upload does not match the scene binding",
            ));
        }
        Ok(())
    }

    fn encode_shadow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        shadow: &ShadowPass<'_>,
        scene: &IndexedScene<'_>,
    ) -> Result<(), GpuError> {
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
        Ok(())
    }

    /// Replays an already submitted shadow pass with resident uniforms and instances.
    /// Returns empty and writer submit-to-completion intervals, including driver latency.
    /// Each sample starts with a drained queue. Command encoding and retirement are excluded.
    pub fn measure_shadow_pass(
        &mut self,
        passes: &ScenePasses<'_>,
    ) -> Result<[Duration; 2], GpuError> {
        self.check_status()?;
        let shadow = passes.shadow.as_ref().ok_or(GpuError::InvalidDescriptor(
            "shadow diagnostic requires a writer",
        ))?;
        self.validate_shadow_maps([Some(shadow), None], &passes.main)?;
        self.wait_idle()?;
        let mut times = [Duration::ZERO; 2];
        for (writer, elapsed) in [false, true].into_iter().zip(&mut times) {
            let serial = self.prepare_submission()?;
            let mut encoder = self.device.create_command_encoder(&Default::default());
            if writer {
                self.encode_shadow(&mut encoder, shadow, &passes.main)?;
            }
            let command = encoder.finish();
            let start = Instant::now();
            let index = self.queue.submit([command]);
            self.submissions.record(serial, index.clone());
            self.wait_for_submission(index)?;
            *elapsed = start.elapsed();
            self.submissions.finish_all();
            self.collect_retired();
        }
        Ok(times)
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

fn set_viewport(pass: &mut wgpu::RenderPass<'_>, rect: crate::PixelRect) {
    let [x, y] = rect.origin;
    let [w, h] = rect.size;
    pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
    pass.set_scissor_rect(x, y, w, h);
}
