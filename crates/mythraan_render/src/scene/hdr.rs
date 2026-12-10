use mythraan_gpu::{
    BindGroupEntry, BindGroupHandle, Binding, BindingKind, BindingLayout, ColorFormat, Gpu,
    GpuError, HdrComposite, PixelRect, RenderPipelineDesc, RenderPipelineHandle, ResourceScope,
    ScopedResource, TextureHandle, Visibility,
};

pub(super) const PASS: &str = "tone map scene";

pub(super) struct HdrTarget {
    color: TextureHandle,
    source: BindGroupHandle,
    pipeline: RenderPipelineHandle,
    display: ColorFormat,
    _ownership: ResourceScope,
}

impl HdrTarget {
    pub(super) async fn new(
        gpu: &mut Gpu,
        extent: [u32; 2],
        display: ColorFormat,
    ) -> Result<Self, GpuError> {
        check_display(display)?;
        let mut ownership = gpu.resource_scope()?;
        let color = gpu.create_hdr_color(extent).await?;
        ownership.track(ScopedResource::Texture(color.clone()));
        let layout = gpu
            .create_uncached_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::Texture,
                visibility: Visibility::Graphics,
            }])
            .await?;
        ownership.track(ScopedResource::BindGroupLayout(layout.clone()));
        let source = gpu
            .create_bind_group(
                &layout,
                &[BindGroupEntry {
                    binding: 0,
                    resource: Binding::Texture(&color),
                }],
            )
            .await?;
        ownership.track(ScopedResource::BindGroup(source.clone()));
        let shader = gpu
            .create_shader(include_str!("../../shaders/tone_map.wgsl"))
            .await?;
        ownership.track(ScopedResource::Shader(shader.clone()));
        let pipeline = gpu
            .create_render_pipeline(RenderPipelineDesc {
                shader,
                groups: vec![layout],
                vertex_entry: "vertex_main".into(),
                fragment_entry: "fragment_main".into(),
                target: display,
                vertex_buffers: Vec::new(),
            })
            .await?;
        ownership.track(ScopedResource::RenderPipeline(pipeline.clone()));
        Ok(Self {
            color,
            source,
            pipeline,
            display,
            _ownership: ownership,
        })
    }

    pub(super) fn matches(&self, display: ColorFormat) -> bool {
        self.display == display
    }

    pub(super) fn composite(&self, viewport: PixelRect) -> HdrComposite<'_> {
        HdrComposite {
            color: &self.color,
            viewport,
            pipeline: &self.pipeline,
            source: &self.source,
        }
    }
}

pub(super) fn check_display(format: ColorFormat) -> Result<(), GpuError> {
    if matches!(format, ColorFormat::Rgba8Srgb | ColorFormat::Bgra8Srgb) {
        Ok(())
    } else {
        Err(GpuError::Unsupported("sRGB display target for HDR scene"))
    }
}
