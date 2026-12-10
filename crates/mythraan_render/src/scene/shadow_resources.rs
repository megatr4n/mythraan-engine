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

macro_rules! shadow_shader {
    ($($extra:expr),*) => {
        concat!(
            include_str!("../../shaders/scene_shadow.wgsl"), "\n",
            include_str!("../../shaders/scene_fog.wgsl"), "\n",
            include_str!("../../shaders/scene_pbr.wgsl"), "\n",
            $($extra),*
        )
    };
}

const SHADOW_SHADER: &str = shadow_shader!(include_str!("../../shaders/scene_pbr_ambient.wgsl"));
const IBL_SHADER: &str = shadow_shader!(include_str!("../../shaders/scene_ibl.wgsl"));
const VIEWPORT_SHADER: &str = shadow_shader!(
    include_str!("../../shaders/scene_pbr_ambient.wgsl"),
    "\n",
    include_str!("../../shaders/editor_viewport.wgsl")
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
    reader_desc: RenderPipelineDesc,
    pub viewport: Option<Viewport>,
    _ownership: ResourceScope,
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
    ) -> Result<Self, GpuError> {
        if !gpu.shadow_capabilities()?.supports(resolution) {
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
        let reader_group = gpu.create_bind_group(&layout, &bindings).await?;
        ownership.track(ScopedResource::BindGroup(reader_group.clone()));
        let writer_group = gpu.create_bind_group(&light_layout, &[light]).await?;
        ownership.track(ScopedResource::BindGroup(writer_group.clone()));
        let shader = gpu
            .create_shader(if scene.environment.is_some() {
                IBL_SHADER
            } else {
                SHADOW_SHADER
            })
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
        let neutral_source = (palette == ViewportPalette::Neutral).then(|| {
            format!(
                "{VIEWPORT_SHADER}\n{}",
                include_str!("../../shaders/editor_viewport_neutral.wgsl")
            )
        });
        let shader = gpu
            .create_shader(neutral_source.as_deref().unwrap_or(VIEWPORT_SHADER))
            .await?;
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
