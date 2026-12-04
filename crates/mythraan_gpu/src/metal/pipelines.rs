use crate::{ColorFormat, DepthFormat, RenderPipelineDesc, VertexFormat, slots::Key};

use super::{
    BindGroupLayoutHandle, Gpu, GpuError, Surface, preferred_surface_format, shaders::Pipeline,
};

/// Identifies a cached render pipeline.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RenderPipelineHandle(pub(super) Key);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum DepthMode {
    ColorOnly,
    Camera(DepthFormat, u32),
    Shadow { constant: i32, slope_bits: u32 },
}

impl DepthMode {
    fn state(self) -> Option<wgpu::DepthStencilState> {
        let (format, comparison, bias) = match self {
            Self::ColorOnly => return None,
            Self::Camera(format, _) => (format, wgpu::CompareFunction::Greater, Default::default()),
            Self::Shadow {
                constant,
                slope_bits,
            } => (
                DepthFormat::Depth32Float,
                wgpu::CompareFunction::Less,
                wgpu::DepthBiasState {
                    constant,
                    slope_scale: f32::from_bits(slope_bits),
                    clamp: 0.0,
                },
            ),
        };
        Some(wgpu::DepthStencilState {
            format: format.backend(),
            depth_write_enabled: Some(true),
            depth_compare: Some(comparison),
            stencil: Default::default(),
            bias,
        })
    }

    fn writes_color(self) -> bool {
        !matches!(self, Self::Shadow { .. })
    }

    fn samples(self) -> u32 {
        match self {
            Self::Camera(_, samples) => samples,
            _ => 1,
        }
    }
}

impl Gpu {
    /// Creates or retrieves a depth-only forward-Z pipeline with the specified bias.
    pub async fn create_shadow_pipeline(
        &mut self,
        desc: crate::ShadowPipelineDesc,
    ) -> Result<RenderPipelineHandle, GpuError> {
        self.check_status()?;
        if !self.shadow_capabilities()?.supports(1) {
            return Err(GpuError::Unsupported("sampled depth attachment"));
        }
        if !desc.slope_bias.is_finite() {
            return Err(GpuError::InvalidDescriptor("non-finite shadow slope bias"));
        }
        let depth = DepthMode::Shadow {
            constant: desc.constant_bias,
            slope_bits: desc.slope_bias.to_bits(),
        };
        // Canonical unused color fields let all render pipelines share the shader reload path.
        let desc = RenderPipelineDesc {
            shader: desc.shader,
            groups: desc.groups,
            vertex_entry: desc.vertex_entry,
            vertex_buffers: desc.vertex_buffers,
            fragment_entry: String::new(),
            target: ColorFormat::Rgba8,
        };
        self.get_render_pipeline(desc, depth).await
    }

    /// Returns the surface's color format.
    ///
    /// For an unconfigured surface, returns the format that configuration
    /// would select. This allows pipeline creation while the drawable is zero-sized.
    pub fn surface_color_format(&self, surface: &Surface) -> Result<ColorFormat, GpuError> {
        self.check_status()?;
        self.check_surface(surface)?;
        let format = if surface.configured {
            surface
                .inner
                .get_configuration()
                .ok_or(GpuError::UnconfiguredSurface)?
                .format
        } else {
            preferred_surface_format(&surface.inner.get_capabilities(&self.adapter).formats)?
        };
        match format {
            wgpu::TextureFormat::Rgba8Unorm => Ok(ColorFormat::Rgba8),
            wgpu::TextureFormat::Rgba8UnormSrgb => Ok(ColorFormat::Rgba8Srgb),
            wgpu::TextureFormat::Bgra8Unorm => Ok(ColorFormat::Bgra8),
            wgpu::TextureFormat::Bgra8UnormSrgb => Ok(ColorFormat::Bgra8Srgb),
            _ => Err(GpuError::Unsupported("surface color format")),
        }
    }

    /// Returns a cached triangle-list pipeline or creates and validates it.
    pub async fn create_render_pipeline(
        &mut self,
        desc: RenderPipelineDesc,
    ) -> Result<RenderPipelineHandle, GpuError> {
        self.get_render_pipeline(desc, DepthMode::ColorOnly).await
    }

    /// Creates or retrieves a pipeline with writable reversed-Z depth.
    pub async fn create_render_pipeline_with_depth(
        &mut self,
        desc: RenderPipelineDesc,
        depth: DepthFormat,
    ) -> Result<RenderPipelineHandle, GpuError> {
        self.get_render_pipeline(desc, DepthMode::Camera(depth, 1))
            .await
    }

    /// Checks support for four color and depth samples and a hardware color resolve.
    pub fn check_msaa4(&self, color: ColorFormat, depth: DepthFormat) -> Result<(), GpuError> {
        use wgpu::TextureFormatFeatureFlags as Flags;

        self.check_status()?;
        let supports = |format, flags| {
            let features = self.adapter.get_texture_format_features(format);
            features
                .allowed_usages
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
                && features.flags.contains(flags)
        };
        if supports(
            color.backend(),
            Flags::MULTISAMPLE_X4 | Flags::MULTISAMPLE_RESOLVE,
        ) && supports(depth.backend(), Flags::MULTISAMPLE_X4)
        {
            Ok(())
        } else {
            Err(GpuError::Unsupported(
                "4x MSAA color/depth and resolve combination",
            ))
        }
    }

    /// Creates or retrieves a four-sample pipeline with writable reversed-Z depth.
    pub async fn create_render_pipeline_msaa4(
        &mut self,
        desc: RenderPipelineDesc,
        depth: DepthFormat,
    ) -> Result<RenderPipelineHandle, GpuError> {
        self.check_msaa4(desc.target, depth)?;
        self.get_render_pipeline(desc, DepthMode::Camera(depth, 4))
            .await
    }

    async fn get_render_pipeline(
        &mut self,
        mut desc: RenderPipelineDesc,
        depth: DepthMode,
    ) -> Result<RenderPipelineHandle, GpuError> {
        self.check_status()?;
        desc.canonicalize();
        let key = (desc, depth);
        if let Some(handle) = self.render_cache.get(&key) {
            self.check_handle_status()?;
            return Ok(handle.clone());
        }
        let desc = &key.0;
        let shader = self
            .shaders
            .get(&desc.shader.0)
            .ok_or(GpuError::InvalidHandle("shader"))?;
        let module = self
            .build_render_pipeline(desc, depth, &shader.module)
            .await?;
        let sizes = render_sizes(shader, desc, depth)?;
        self.check_handle_status()?;
        let handle =
            RenderPipelineHandle(self.render_pipelines.insert(Pipeline::new(module, sizes)));
        self.render_cache.insert(key, handle.clone());
        Ok(handle)
    }

    /// Invalidates aliases of this cached render pipeline and defers release.
    pub fn destroy_render_pipeline(
        &mut self,
        handle: &RenderPipelineHandle,
    ) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "render pipeline", |gpu| {
            &mut gpu.render_pipelines
        })?;
        self.render_cache.remove_value(handle);
        Ok(())
    }

    pub(super) async fn build_render_pipeline(
        &self,
        desc: &RenderPipelineDesc,
        depth: DepthMode,
        shader: &wgpu::ShaderModule,
    ) -> Result<wgpu::RenderPipeline, GpuError> {
        let limits = self.device.limits();
        if desc.vertex_buffers.len() > limits.max_vertex_buffers as usize
            || desc
                .vertex_buffers
                .iter()
                .any(|buffer| buffer.stride > u64::from(limits.max_vertex_buffer_array_stride))
        {
            return Err(GpuError::InvalidDescriptor(
                "vertex layout outside device limits",
            ));
        }
        let target = desc.target.backend();
        if depth.writes_color()
            && !self
                .adapter
                .get_texture_format_features(target)
                .allowed_usages
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(GpuError::Unsupported("render target format"));
        }
        let groups = self.pipeline_groups(&desc.groups)?;
        let attributes: Vec<Vec<_>> = desc
            .vertex_buffers
            .iter()
            .map(|buffer| {
                buffer
                    .attributes
                    .iter()
                    .map(|attribute| wgpu::VertexAttribute {
                        offset: attribute.offset,
                        shader_location: attribute.location,
                        format: match attribute.format {
                            VertexFormat::Float32x2 => wgpu::VertexFormat::Float32x2,
                            VertexFormat::Float32x3 => wgpu::VertexFormat::Float32x3,
                            VertexFormat::Float32x4 => wgpu::VertexFormat::Float32x4,
                        },
                    })
                    .collect()
            })
            .collect();
        let buffers: Vec<_> = desc
            .vertex_buffers
            .iter()
            .zip(&attributes)
            .map(|(buffer, attributes)| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: buffer.stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes,
                })
            })
            .collect();
        self.checked(|device| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                bind_group_layouts: &groups,
                ..Default::default()
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(&desc.vertex_entry),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: Default::default(),
                depth_stencil: depth.state(),
                multisample: wgpu::MultisampleState {
                    count: depth.samples(),
                    ..Default::default()
                },
                fragment: depth.writes_color().then_some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(&desc.fragment_entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
        .await
    }

    pub(super) fn pipeline_groups(
        &self,
        groups: &[BindGroupLayoutHandle],
    ) -> Result<Vec<Option<&wgpu::BindGroupLayout>>, GpuError> {
        if groups.len() > self.device.limits().max_bind_groups as usize {
            return Err(GpuError::InvalidDescriptor("too many pipeline bind groups"));
        }
        groups
            .iter()
            .map(|handle| self.layout(handle).map(Some))
            .collect()
    }
}

pub(super) fn render_sizes(
    shader: &super::shaders::Shader,
    desc: &RenderPipelineDesc,
    depth: DepthMode,
) -> Result<crate::shader_interface::BufferSizes, GpuError> {
    use wgpu::naga::ShaderStage;
    let stages = [
        (ShaderStage::Vertex, desc.vertex_entry.as_str()),
        (ShaderStage::Fragment, desc.fragment_entry.as_str()),
    ];
    shader.pipeline_buffer_sizes(if depth.writes_color() {
        &stages
    } else {
        &stages[..1]
    })
}

#[cfg(test)]
mod depth_tests {
    use super::*;
    use crate::model_test::adapter::block_on;

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn depth_is_part_of_pipeline_identity_across_shader_reload() -> Result<(), GpuError> {
        const SOURCE: &str = "
            @vertex fn vs() -> @builtin(position) vec4f { return vec4f(1.0); }
            @fragment fn fs() -> @location(0) vec4f { return vec4f(0.5); }
        ";
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let shader = gpu.create_shader(SOURCE).await?;
            let desc = RenderPipelineDesc {
                shader: shader.clone(),
                groups: vec![],
                vertex_entry: "vs".into(),
                fragment_entry: "fs".into(),
                vertex_buffers: vec![],
                target: ColorFormat::Rgba8,
            };
            let writer_desc = crate::ShadowPipelineDesc {
                shader: shader.clone(),
                groups: vec![],
                vertex_entry: "vs".into(),
                vertex_buffers: vec![],
                constant_bias: 1,
                slope_bias: 1.0,
            };
            let shadow = gpu.create_shadow_pipeline(writer_desc.clone()).await?;
            let mut other_bias = writer_desc.clone();
            other_bias.slope_bias = 0.5;
            assert_ne!(shadow, gpu.create_shadow_pipeline(other_bias).await?);
            let plain = gpu.create_render_pipeline(desc.clone()).await?;
            let depth = DepthFormat::Depth32Float;
            let layered = gpu
                .create_render_pipeline_with_depth(desc.clone(), depth)
                .await?;
            assert_ne!(plain, layered);
            assert_ne!(shadow, layered);
            gpu.replace_shader(&shader, &SOURCE.replace("0.5", "0.6"))
                .await?;
            assert_eq!(shadow, gpu.create_shadow_pipeline(writer_desc).await?);
            assert_eq!(plain, gpu.create_render_pipeline(desc.clone()).await?);
            assert_eq!(
                layered,
                gpu.create_render_pipeline_with_depth(desc, depth).await?
            );
            Ok(())
        })
    }
}
