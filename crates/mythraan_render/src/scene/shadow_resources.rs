use super::gpu_data::SceneGpu;
use mythraan_gpu::{
    BindGroupEntry, BindGroupHandle, BindGroupLayoutHandle, Binding, BindingKind, BindingLayout,
    BufferHandle, BufferKind, ColorFormat, DepthFormat, DepthTextureHandle, Gpu, GpuError,
    RenderPipelineDesc, RenderPipelineHandle, ResourceScope, ScopedResource, ShadowPipelineDesc,
    VertexAttribute, VertexFormat, VertexLayout, Visibility,
};

pub(super) const LIGHT_BYTES: usize = 80;

pub(super) struct ShadowResources {
    pub resolution: u32,
    pub map: DepthTextureHandle,
    pub uniform: BufferHandle,
    pub writer_group: BindGroupHandle,
    pub reader_group: BindGroupHandle,
    pub empty: BindGroupHandle,
    pub writer: RenderPipelineHandle,
    pub reader: RenderPipelineHandle,
    reader_layout: BindGroupLayoutHandle,
    pub viewport: Option<Viewport>,
    _ownership: ResourceScope,
}

pub(super) struct Viewport {
    pub plain: RenderPipelineHandle,
    pub grid: RenderPipelineHandle,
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
        let layout = gpu
            .create_uncached_bind_group_layout(&[
                entry(0, BindingKind::Uniform),
                entry(1, BindingKind::Uniform),
                entry(2, BindingKind::DepthTexture),
                entry(3, BindingKind::ComparisonSampler),
            ])
            .await?;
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
        let reader_group = gpu
            .create_bind_group(
                &layout,
                &[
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
                ],
            )
            .await?;
        ownership.track(ScopedResource::BindGroup(reader_group.clone()));
        let writer_group = gpu.create_bind_group(&light_layout, &[light]).await?;
        ownership.track(ScopedResource::BindGroup(writer_group.clone()));
        let shader = gpu
            .create_shader(include_str!("../../shaders/scene_shadow.wgsl"))
            .await?;
        ownership.track(ScopedResource::Shader(shader.clone()));
        let vertices = VertexLayout {
            stride: 32,
            attributes: vec![
                VertexAttribute {
                    offset: 0,
                    location: 0,
                    format: VertexFormat::Float32x3,
                },
                VertexAttribute {
                    offset: 12,
                    location: 1,
                    format: VertexFormat::Float32x3,
                },
            ],
        };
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
        let reader = gpu
            .create_render_pipeline_with_depth(
                RenderPipelineDesc {
                    shader,
                    groups: vec![
                        layout.clone(),
                        scene.material_layout.clone(),
                        scene.object_layout.clone(),
                    ],
                    vertex_entry: "vertex_main".into(),
                    fragment_entry: "fragment_main".into(),
                    vertex_buffers: vec![vertices],
                    target: color,
                },
                DepthFormat::Depth32Float,
            )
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
            reader_layout: layout,
            viewport: None,
            _ownership: ownership,
        })
    }

    pub async fn enable_viewport(
        &mut self,
        gpu: &mut Gpu,
        target: ColorFormat,
    ) -> Result<(), GpuError> {
        if self.viewport.is_some() {
            return Ok(());
        }
        let mut ownership = gpu.resource_scope()?;
        let shader = gpu
            .create_shader(concat!(
                include_str!("../../shaders/scene_shadow.wgsl"),
                "\n",
                include_str!("../../shaders/editor_viewport.wgsl"),
            ))
            .await?;
        ownership.track(ScopedResource::Shader(shader.clone()));
        let descriptor = |fragment: &str| RenderPipelineDesc {
            shader: shader.clone(),
            groups: vec![self.reader_layout.clone()],
            vertex_entry: "viewport_vertex".into(),
            fragment_entry: fragment.into(),
            vertex_buffers: Vec::new(),
            target,
        };
        let plain = gpu
            .create_render_pipeline_with_depth(
                descriptor("viewport_plain"),
                DepthFormat::Depth32Float,
            )
            .await?;
        ownership.track(ScopedResource::RenderPipeline(plain.clone()));
        let grid = gpu
            .create_render_pipeline_with_depth(
                descriptor("viewport_grid"),
                DepthFormat::Depth32Float,
            )
            .await?;
        ownership.track(ScopedResource::RenderPipeline(grid.clone()));
        self.viewport = Some(Viewport {
            plain,
            grid,
            _ownership: ownership,
        });
        Ok(())
    }
}
