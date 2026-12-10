use std::{collections::BTreeMap, ops::Range, sync::Arc};

use crate::{ColorFormat, PixelRect, UiFrame, UiTextureUpdate};

use super::{Gpu, GpuError};

const STRIDE: u64 = 20;

struct Atlas {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}

/// GPU-owned painter for premultiplied UI triangles, bound to its original device.
/// Draw through the scene frame path so the UI shares the scene submission.
pub struct UiPainter {
    owner: Arc<()>,
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    extent: [u32; 2],
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    atlases: BTreeMap<u64, Atlas>,
    vertices: Stream,
    indices: Stream,
    draws: Vec<(PixelRect, u64, Range<u32>)>,
}

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    buffer: Option<wgpu::Buffer>,
}

impl Stream {
    fn upload(&mut self, gpu: &Gpu, usage: wgpu::BufferUsages) -> Result<(), GpuError> {
        let needed = self.bytes.len() as u64;
        if needed == 0 {
            return Ok(());
        }
        let limit = gpu.device.limits().max_buffer_size;
        if needed > limit {
            return Err(GpuError::InvalidDescriptor(
                "UI stream exceeds device limit",
            ));
        }
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size() < needed)
        {
            self.buffer = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("UI stream"),
                size: needed.next_power_of_two().min(limit),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.buffer {
            gpu.queue.write_buffer(buffer, 0, &self.bytes);
        }
        Ok(())
    }
}

impl Gpu {
    /// Creates the painter. WGSL must expose `vs_main` and `fs_main` for UI vertices
    /// and a filterable texture plus sampler at group zero.
    pub async fn create_ui_painter(
        &self,
        format: ColorFormat,
        shader: &str,
    ) -> Result<UiPainter, GpuError> {
        self.make_ui_painter(format, shader, true).await
    }

    /// Creates a painter for display passes without a scene depth attachment.
    pub async fn create_display_ui_painter(
        &self,
        format: ColorFormat,
        shader: &str,
    ) -> Result<UiPainter, GpuError> {
        self.make_ui_painter(format, shader, false).await
    }

    async fn make_ui_painter(
        &self,
        format: ColorFormat,
        shader: &str,
        depth: bool,
    ) -> Result<UiPainter, GpuError> {
        use wgpu::{BindingType, ShaderStages, TextureSampleType, TextureViewDimension};
        let format = format.backend();
        if !format.is_srgb() {
            return Err(GpuError::Unsupported("editor UI requires sRGB output"));
        }
        let (pipeline, layout, sampler) = self.checked(|device| {
            let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: ShaderStages::FRAGMENT,
                ty,
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("UI atlas"),
                entries: &[
                    entry(0, BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    }),
                    entry(1, BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                ],
            });
            let signature = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("UI painter"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("UI painter"),
                source: wgpu::ShaderSource::Wgsl(shader.into()),
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("UI painter"),
                layout: Some(&signature),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: STRIDE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: depth.then_some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            (pipeline, layout, sampler)
        }).await?;
        Ok(UiPainter {
            owner: Arc::clone(&self.surface_owner),
            pipeline,
            format,
            extent: [0; 2],
            layout,
            sampler,
            atlases: BTreeMap::new(),
            vertices: Stream::default(),
            indices: Stream::default(),
            draws: Vec::new(),
        })
    }
}

impl UiPainter {
    /// Applies atlas updates and uploads clipped batches into reusable buffers.
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        frame: &UiFrame,
        extent: [u32; 2],
    ) -> Result<(), GpuError> {
        gpu.check_status()?;
        if !Arc::ptr_eq(&self.owner, &gpu.surface_owner) {
            return Err(GpuError::InvalidHandle("UI painter"));
        }
        for update in &frame.textures {
            self.update_atlas(gpu, update)?;
        }
        self.vertices.bytes.clear();
        self.indices.bytes.clear();
        self.draws.clear();
        let [width, height] = extent.map(|dimension| dimension.max(1) as f32);
        for mesh in frame
            .meshes
            .iter()
            .filter(|mesh| mesh.clip.fits(extent) && !mesh.indices.is_empty())
        {
            if !mesh.indices.len().is_multiple_of(3) || !self.atlases.contains_key(&mesh.texture) {
                return Err(GpuError::InvalidDescriptor("invalid UI batch"));
            }
            let base = u32::try_from(self.vertices.bytes.len() as u64 / STRIDE)
                .map_err(|_| GpuError::InvalidDescriptor("too many UI vertices"))?;
            let first = self.index_count()?;
            for &index in &mesh.indices {
                let index = ((index as usize) < mesh.vertices.len())
                    .then(|| base.checked_add(index))
                    .flatten()
                    .ok_or(GpuError::InvalidDescriptor("invalid UI vertex index"))?;
                self.indices.bytes.extend(index.to_le_bytes());
            }
            for vertex in &mesh.vertices {
                let [x, y] = vertex.position;
                for value in [x * (2.0 / width) - 1.0, 1.0 - y * (2.0 / height)]
                    .into_iter()
                    .chain(vertex.uv)
                {
                    self.vertices.bytes.extend(value.to_le_bytes());
                }
                self.vertices.bytes.extend(vertex.color);
            }
            self.draws
                .push((mesh.clip, mesh.texture, first..self.index_count()?));
        }
        self.vertices.upload(gpu, wgpu::BufferUsages::VERTEX)?;
        self.indices.upload(gpu, wgpu::BufferUsages::INDEX)?;
        self.extent = extent;
        Ok(())
    }

    fn index_count(&self) -> Result<u32, GpuError> {
        u32::try_from(self.indices.bytes.len() / 4)
            .map_err(|_| GpuError::InvalidDescriptor("too many UI indices"))
    }

    fn update_atlas(&mut self, gpu: &Gpu, update: &UiTextureUpdate) -> Result<(), GpuError> {
        let [width, height] = update.size;
        let max = gpu.device.limits().max_texture_dimension_2d;
        if width == 0
            || height == 0
            || width > max
            || height > max
            || u64::from(width) * u64::from(height) != update.pixels.len() as u64
        {
            return Err(GpuError::InvalidDescriptor(
                "invalid UI atlas extent or pixels",
            ));
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        if update.origin.is_none() {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("UI atlas"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("UI atlas"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.atlases
                .insert(update.texture, Atlas { texture, group });
        }
        let atlas = self
            .atlases
            .get(&update.texture)
            .ok_or(GpuError::InvalidHandle("UI atlas"))?;
        let [x, y] = update.origin.unwrap_or_default();
        if !(PixelRect {
            origin: [x, y],
            size: update.size,
        })
        .fits([atlas.texture.width(), atlas.texture.height()])
        {
            return Err(GpuError::InvalidDescriptor(
                "UI atlas patch outside the image",
            ));
        }
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            update.pixels.as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            size,
        );
        Ok(())
    }

    /// Releases atlas IDs after encoding. In-flight commands retain their own references.
    pub fn release(&mut self, handles: &[u64]) {
        for handle in handles {
            self.atlases.remove(handle);
        }
    }

    pub(super) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, extent: [u32; 2]) {
        let (Some(vertices), Some(indices)) = (&self.vertices.buffer, &self.indices.buffer) else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_viewport(0.0, 0.0, extent[0] as f32, extent[1] as f32, 0.0, 1.0);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for (clip, texture, range) in &self.draws {
            if let Some(atlas) = self.atlases.get(texture) {
                let [x, y] = clip.origin;
                let [w, h] = clip.size;
                pass.set_scissor_rect(x, y, w, h);
                pass.set_bind_group(0, &atlas.group, &[]);
                pass.draw_indexed(range.clone(), 0, 0..1);
            }
        }
    }
}

/// Scene viewport and the painter whose prepared triangles cover the entire drawable.
pub struct SceneOverlay<'a> {
    /// Physical extent and origin of the opaque scene.
    pub viewport: PixelRect,
    /// Painter prepared for the whole drawable.
    pub painter: &'a UiPainter,
}

impl UiPainter {
    pub(super) fn validate_target(
        &self,
        gpu: &Gpu,
        viewport: PixelRect,
        extent: [u32; 2],
        target: &wgpu::Texture,
    ) -> Result<(), GpuError> {
        if !Arc::ptr_eq(&self.owner, &gpu.surface_owner) {
            return Err(GpuError::InvalidHandle("UI painter"));
        }
        if !viewport.fits(extent)
            || self.extent != extent
            || self.format != target.format()
            || target.sample_count() != 1
        {
            return Err(GpuError::InvalidDescriptor(
                "UI requires a matching single-sampled scene target",
            ));
        }
        Ok(())
    }
}
