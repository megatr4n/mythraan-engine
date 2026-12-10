use crate::readback_rows::RgbaRows;

use super::{
    BatchEncoding, Gpu, GpuError, IndexedDraw, IndexedPass, IndexedScene, TextureHandle, WindowDraw,
};

impl Gpu {
    /// Clears and draws to a readback target, then returns tightly packed RGBA8.
    ///
    /// The target must be an RGBA8 readback color texture. Rows are returned in
    /// top-to-bottom order with the target's original sRGB or linear encoding.
    /// The operation waits for the draw and copy and is intended for diagnostics.
    pub async fn capture_indexed_rgba8(
        &mut self,
        target: &TextureHandle,
        clear: [f64; 4],
        draw: IndexedDraw<'_>,
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_indexed_passes_rgba8(
            target,
            &[IndexedPass {
                color: None,
                clear,
                draw,
            }],
        )
        .await
    }

    /// Encodes the indexed passes, reads back the frame output, and waits for completion.
    ///
    /// Passes follow the same ordering and upload rules as the window path.
    pub async fn capture_indexed_passes_rgba8(
        &mut self,
        target: &TextureHandle,
        passes: &[IndexedPass<'_>],
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_draw(target, WindowDraw::Indexed(passes)).await
    }

    /// Captures an instanced scene to an sRGB readback target.
    pub async fn capture_indexed_scene_rgba8(
        &mut self,
        target: &TextureHandle,
        scene: IndexedScene<'_>,
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_indexed_scene_rgba8_on_submit(target, scene, || {})
            .await
    }

    /// Captures a scene and reports acceptance of its command buffer before readback.
    pub async fn capture_indexed_scene_rgba8_on_submit(
        &mut self,
        target: &TextureHandle,
        scene: IndexedScene<'_>,
        on_submit: impl FnMut(),
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_scene_passes_rgba8_on_submit(target, scene.into(), on_submit)
            .await
    }

    /// Encodes the ordered shadow and opaque passes in the same submission.
    pub async fn capture_scene_passes_rgba8_on_submit(
        &mut self,
        target: &TextureHandle,
        scene: super::ScenePasses<'_>,
        on_submit: impl FnMut(),
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_scene_with_background(target, scene, None, on_submit)
            .await
    }

    /// Captures the same fullscreen background and opaque scene as the window path.
    pub async fn capture_scene_with_background(
        &mut self,
        target: &TextureHandle,
        scene: super::ScenePasses<'_>,
        background: Option<&super::RenderPipelineHandle>,
        on_submit: impl FnMut(),
    ) -> Result<Vec<u8>, GpuError> {
        let attachments = super::SceneTarget {
            background,
            ..Default::default()
        };
        self.capture_scene_to_target(target, scene, attachments, on_submit)
            .await
    }

    /// Captures a scene after the optional four-sample color resolve.
    pub async fn capture_scene_to_target(
        &mut self,
        target: &TextureHandle,
        scene: super::ScenePasses<'_>,
        attachments: super::SceneTarget<'_>,
        on_submit: impl FnMut(),
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_scene_with_cascades(target, (scene, None), attachments, on_submit)
            .await
    }

    /// Captures the opaque scene with an optional second depth writer.
    pub async fn capture_scene_with_cascades(
        &mut self,
        target: &TextureHandle,
        (scene, far_shadow): (super::ScenePasses<'_>, Option<super::ShadowPass<'_>>),
        attachments: super::SceneTarget<'_>,
        mut on_submit: impl FnMut(),
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_draw(
            target,
            WindowDraw::Scene(
                &scene,
                super::ScenePresentation {
                    scene: attachments,
                    overlay: None,
                    hdr: None,
                    far_shadow,
                },
                &mut BatchEncoding::default(),
                &mut on_submit,
            ),
        )
        .await
    }

    /// Reads the final sRGB output of an HDR scene and optional Studio overlay.
    pub async fn capture_hdr_scene(
        &mut self,
        target: &TextureHandle,
        scene: super::ScenePasses<'_>,
        background: Option<&super::RenderPipelineHandle>,
        (hdr, overlay): (super::HdrComposite<'_>, Option<super::SceneOverlay<'_>>),
        mut on_submit: impl FnMut(),
    ) -> Result<Vec<u8>, GpuError> {
        self.capture_draw(
            target,
            WindowDraw::Scene(
                &scene,
                super::ScenePresentation {
                    scene: super::SceneTarget {
                        multisampled_color: None,
                        background,
                    },
                    overlay,
                    hdr: Some(hdr),
                    far_shadow: None,
                },
                &mut BatchEncoding::default(),
                &mut on_submit,
            ),
        )
        .await
    }

    async fn capture_draw(
        &mut self,
        target: &TextureHandle,
        draw: WindowDraw<'_>,
    ) -> Result<Vec<u8>, GpuError> {
        self.check_status()?;
        let texture = self
            .textures
            .get(&target.0)
            .ok_or(GpuError::InvalidHandle("texture"))?;
        if !texture
            .usage()
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC)
            || !matches!(
                texture.format(),
                wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb
            )
        {
            return Err(GpuError::InvalidDescriptor(
                "readback requires an RGBA8 readback target",
            ));
        }
        let extent = texture.size();
        let rows = RgbaRows::new(
            [extent.width, extent.height],
            wgpu::COPY_BYTES_PER_ROW_ALIGNMENT,
        )
        .filter(|rows| rows.size() <= self.device.limits().max_buffer_size)
        .ok_or(GpuError::InvalidDescriptor(
            "readback extent outside buffer limits",
        ))?;
        let readback = self
            .checked(|device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Mythraan color readback"),
                    size: rows.size(),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            })
            .await?;
        let serial = self.prepare_submission()?;
        let texture = self
            .textures
            .get(&target.0)
            .ok_or(GpuError::InvalidHandle("texture"))?;
        let view = self.color_attachment(target)?;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut on_submit = None;
        let staging = match draw {
            WindowDraw::Indexed(passes) => {
                self.encode_indexed_frame(&mut encoder, view, passes, serial)?
            }
            WindowDraw::Scene(scene, attachments, timing, callback) => {
                on_submit = Some(callback);
                Some(self.encode_scene(&mut encoder, view, scene, serial, timing, attachments)?)
            }
            WindowDraw::Linear(_) => {
                return Err(GpuError::InvalidDescriptor(
                    "readback requires indexed geometry",
                ));
            }
        };
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(rows.pitch),
                    rows_per_image: Some(extent.height),
                },
            },
            extent,
        );
        let (send, receive) = std::sync::mpsc::channel();
        encoder.map_buffer_on_submit(&readback, wgpu::MapMode::Read, .., move |result| {
            let _ = send.send(result);
        });
        let commands = encoder.finish();
        self.check_status()?;
        if let Some(staging) = staging {
            staging.before_submit();
        }
        let fence = self.queue.submit([commands]);
        self.submissions.record(serial, fence.clone());
        if let Some(on_submit) = on_submit {
            self.check_status()?;
            on_submit();
        }
        self.wait_for_submission(fence)?;
        self.submissions.finish_all();
        self.collect_retired();
        receive
            .try_recv()
            .map_err(|error| GpuError::Completion(error.to_string()))?
            .map_err(|error| GpuError::Completion(error.to_string()))?;
        let mapped = readback
            .get_mapped_range(..)
            .map_err(|error| GpuError::Backend(error.to_string()))?;
        let pixels = rows
            .packed(&mapped)
            .ok_or(GpuError::Backend("could not pack readback pixels".into()))?;
        drop(mapped);
        readback.unmap();
        Ok(pixels)
    }
}
