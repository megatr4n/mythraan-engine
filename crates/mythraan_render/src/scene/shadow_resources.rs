use super::{
    EnvironmentGpu,
    gpu_data::{SceneGpu, opaque_vertex_layout},
};
use mythraan_gpu::{
    BindGroupEntry, BindGroupHandle, Binding, BindingKind, BindingLayout, BufferHandle, BufferKind,
    ColorFormat, DepthFormat, DepthTextureHandle, Gpu, GpuError, RenderPipelineDesc,
    RenderPipelineHandle, ResourceScope, ScopedResource, ShadowPipelineDesc, Visibility,
};

pub(super) const LIGHT_BYTES: usize = 80;

const SINGLE: &str = include_str!("../../shaders/scene_shadow_single.wgsl");
const CASCADES: &str = include_str!("../../shaders/scene_shadow_cascades.wgsl");
const AMBIENT: &str = include_str!("../../shaders/scene_pbr_ambient.wgsl");
const IBL: &str = include_str!("../../shaders/scene_ibl.wgsl");
const VIEWPORT: &str = include_str!("../../shaders/editor_viewport.wgsl");
const SHADOW_COMMON: &str = concat!(
    include_str!("../../shaders/scene_shadow.wgsl"),
    "\n",
    include_str!("../../shaders/scene_fog.wgsl"),
    "\n",
    include_str!("../../shaders/scene_pbr.wgsl")
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewportPalette {
    Studio,
    Neutral,
}

pub(super) struct ShadowResources {
    pub resolution: u32,
    pub map: DepthTextureHandle,
    pub uniform: BufferHandle,
    pub writer_group: BindGroupHandle,
    pub reader_group: BindGroupHandle,
    pub empty: BindGroupHandle,
    pub writer: RenderPipelineHandle,
    pub reader: RenderPipelineHandle,
    pub far: Option<FarShadow>,
    reader_desc: RenderPipelineDesc,
    pub viewport: Option<Viewport>,
    _ownership: ResourceScope,
}

pub(super) struct FarShadow {
    pub resolution: u32,
    pub map: DepthTextureHandle,
    pub uniform: BufferHandle,
    pub writer_group: BindGroupHandle,
}

pub(super) struct Viewport {
    pub plain: RenderPipelineHandle,
    pub grid: RenderPipelineHandle,
    pub reader_msaa4: Option<RenderPipelineHandle>,
    pub palette: ViewportPalette,
    _ownership: ResourceScope,
}

impl ShadowResources {
    pub async fn new(
        gpu: &mut Gpu,
        scene: &SceneGpu,
        color: ColorFormat,
        resolution: u32,
        far_resolution: Option<u32>,
    ) -> Result<Self, GpuError> {
        let caps = gpu.shadow_capabilities()?;
        if !caps.supports(resolution) || far_resolution.is_some_and(|size| !caps.supports(size)) {
            return Err(GpuError::Unsupported(
                "requested directional shadow map resolution",
            ));
        }
        let mut ownership = gpu.resource_scope()?;
        let map = gpu.create_sampled_depth([resolution; 2], DepthFormat::Depth32Float)?;
        ownership.track(ScopedResource::DepthTexture(map.clone()));
        let sampler = gpu.create_shadow_sampler().await?;
        ownership.track(ScopedResource::Sampler(sampler.clone()));
        let uniform = gpu
            .create_buffer(LIGHT_BYTES as u64, BufferKind::Uniform)
            .await?;
        ownership.track(ScopedResource::Buffer(uniform.clone()));
        let entry = |binding, kind| BindingLayout {
            binding,
            kind,
            visibility: Visibility::Graphics,
        };
        let mut entries = vec![
            entry(0, BindingKind::Uniform),
            entry(1, BindingKind::Uniform),
            entry(2, BindingKind::DepthTexture),
            entry(3, BindingKind::ComparisonSampler),
        ];
        if scene.environment.is_some() {
            entries.extend(EnvironmentGpu::layouts());
        }
        if far_resolution.is_some() {
            entries.extend([
                entry(8, BindingKind::Uniform),
                entry(9, BindingKind::DepthTexture),
            ]);
        }
        let layout = gpu.create_uncached_bind_group_layout(&entries).await?;
        ownership.track(ScopedResource::BindGroupLayout(layout.clone()));
        let light_layout = gpu
            .create_uncached_bind_group_layout(&[entry(1, BindingKind::Uniform)])
            .await?;
        ownership.track(ScopedResource::BindGroupLayout(light_layout.clone()));
        let empty_layout = gpu.create_uncached_bind_group_layout(&[]).await?;
        ownership.track(ScopedResource::BindGroupLayout(empty_layout.clone()));
        let empty = gpu.create_bind_group(&empty_layout, &[]).await?;
        ownership.track(ScopedResource::BindGroup(empty.clone()));
        let light = BindGroupEntry {
            binding: 1,
            resource: Binding::Buffer(&uniform),
        };
        let mut bindings = vec![
            BindGroupEntry {
                binding: 0,
                resource: Binding::Buffer(&scene.globals),
            },
            light,
            BindGroupEntry {
                binding: 2,
                resource: Binding::DepthTexture(&map),
            },
            BindGroupEntry {
                binding: 3,
                resource: Binding::Sampler(&sampler),
            },
        ];
        if let Some(environment) = &scene.environment {
            bindings.extend(environment.entries());
        }
        let far = if let Some(size) = far_resolution {
            let map = gpu.create_sampled_depth([size; 2], DepthFormat::Depth32Float)?;
            ownership.track(ScopedResource::DepthTexture(map.clone()));
            let uniform = gpu
                .create_buffer(LIGHT_BYTES as u64, BufferKind::Uniform)
                .await?;
            ownership.track(ScopedResource::Buffer(uniform.clone()));
            let writer_group = gpu
                .create_bind_group(
                    &light_layout,
                    &[BindGroupEntry {
                        binding: 1,
                        resource: Binding::Buffer(&uniform),
                    }],
                )
                .await?;
            ownership.track(ScopedResource::BindGroup(writer_group.clone()));
            Some(FarShadow {
                resolution: size,
                map,
                uniform,
                writer_group,
            })
        } else {
            None
        };
        if let Some(far) = &far {
            bindings.extend([
                BindGroupEntry {
                    binding: 8,
                    resource: Binding::Buffer(&far.uniform),
                },
                BindGroupEntry {
                    binding: 9,
                    resource: Binding::DepthTexture(&far.map),
                },
            ]);
        }
        let reader_group = gpu.create_bind_group(&layout, &bindings).await?;
        ownership.track(ScopedResource::BindGroup(reader_group.clone()));
        let writer_group = gpu.create_bind_group(&light_layout, &[light]).await?;
        ownership.track(ScopedResource::BindGroup(writer_group.clone()));
        let visibility = if far.is_some() { CASCADES } else { SINGLE };
        let lighting = if scene.environment.is_some() {
            IBL
        } else {
            AMBIENT
        };
        let shader = gpu
            .create_shader(&format!("{SHADOW_COMMON}\n{visibility}\n{lighting}"))
            .await?;
        ownership.track(ScopedResource::Shader(shader.clone()));
        let vertices = opaque_vertex_layout();
        let writer = gpu
            .create_shadow_pipeline(ShadowPipelineDesc {
                shader: shader.clone(),
                groups: vec![light_layout, empty_layout, scene.object_layout.clone()],
                vertex_entry: "caster".into(),
                vertex_buffers: vec![vertices.clone()],
                constant_bias: 1,
                slope_bias: 1.5,
            })
            .await?;
        ownership.track(ScopedResource::RenderPipeline(writer.clone()));
        let reader_desc = RenderPipelineDesc {
            shader,
            groups: vec![
                layout,
                scene.material_layout.clone(),
                scene.object_layout.clone(),
            ],
            vertex_entry: "vertex_main".into(),
            fragment_entry: "fragment_main".into(),
            vertex_buffers: vec![vertices],
            target: color,
        };
        let reader = gpu
            .create_render_pipeline_with_depth(reader_desc.clone(), DepthFormat::Depth32Float)
            .await?;
        ownership.track(ScopedResource::RenderPipeline(reader.clone()));
        Ok(Self {
            resolution,
            map,
            uniform,
            writer_group,
            reader_group,
            empty,
            writer,
            reader,
            far,
            reader_desc,
            viewport: None,
            _ownership: ownership,
        })
    }

    pub async fn enable_viewport(
        &mut self,
        gpu: &mut Gpu,
        target: ColorFormat,
        msaa4: bool,
        palette: ViewportPalette,
    ) -> Result<(), GpuError> {
        if let Some(viewport) = &self.viewport {
            return if viewport.reader_msaa4.is_some() == msaa4 && viewport.palette == palette {
                Ok(())
            } else {
                Err(GpuError::InvalidDescriptor(
                    "viewport sample count and palette are fixed at setup",
                ))
            };
        }
        let mut ownership = gpu.resource_scope()?;
        let visibility = if self.far.is_some() { CASCADES } else { SINGLE };
        let neutral_source = if palette == ViewportPalette::Neutral {
            include_str!("../../shaders/editor_viewport_neutral.wgsl")
        } else {
            ""
        };
        let source =
            format!("{SHADOW_COMMON}\n{visibility}\n{AMBIENT}\n{VIEWPORT}\n{neutral_source}");
        let shader = gpu.create_shader(&source).await?;
        ownership.track(ScopedResource::Shader(shader.clone()));
        let descriptor = |fragment: &str| RenderPipelineDesc {
            shader: shader.clone(),
            groups: self.reader_desc.groups.iter().take(1).cloned().collect(),
            vertex_entry: "viewport_vertex".into(),
            fragment_entry: fragment.into(),
            vertex_buffers: Vec::new(),
            target,
        };
        let [plain_entry, grid_entry] = match palette {
            ViewportPalette::Studio => ["viewport_plain", "viewport_grid"],
            ViewportPalette::Neutral => ["preview_plain", "preview_grid"],
        };
        let plain = viewport_pipeline(gpu, descriptor(plain_entry), msaa4).await?;
        ownership.track(ScopedResource::RenderPipeline(plain.clone()));
        let grid = viewport_pipeline(gpu, descriptor(grid_entry), msaa4).await?;
        ownership.track(ScopedResource::RenderPipeline(grid.clone()));
        let reader_msaa4 = if msaa4 {
            let reader = viewport_pipeline(gpu, self.reader_desc.clone(), true).await?;
            ownership.track(ScopedResource::RenderPipeline(reader.clone()));
            Some(reader)
        } else {
            None
        };
        self.viewport = Some(Viewport {
            plain,
            grid,
            reader_msaa4,
            palette,
            _ownership: ownership,
        });
        Ok(())
    }

    pub fn msaa4(&self) -> bool {
        self.viewport
            .as_ref()
            .is_some_and(|v| v.reader_msaa4.is_some())
    }

    pub fn opaque_pipeline(&self) -> &RenderPipelineHandle {
        self.viewport
            .as_ref()
            .and_then(|v| v.reader_msaa4.as_ref())
            .unwrap_or(&self.reader)
    }
}

async fn viewport_pipeline(
    gpu: &mut Gpu,
    desc: RenderPipelineDesc,
    msaa4: bool,
) -> Result<RenderPipelineHandle, GpuError> {
    let depth = DepthFormat::Depth32Float;
    if msaa4 {
        gpu.create_render_pipeline_msaa4(desc, depth).await
    } else {
        gpu.create_render_pipeline_with_depth(desc, depth).await
    }
}
