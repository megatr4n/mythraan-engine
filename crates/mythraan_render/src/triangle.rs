use mythraan_gpu::{
    BufferHandle, BufferKind, BufferUpload, ColorFormat, Gpu, GpuError, RenderPipelineDesc,
    RenderPipelineHandle, ShaderHandle, SurfaceDraw, VertexAttribute, VertexFormat, VertexLayout,
};

pub(crate) const TRIANGLE_WGSL: &str = include_str!("../shaders/triangle.wgsl");

pub(crate) struct Triangle {
    shader: ShaderHandle,
    pipeline: RenderPipelineHandle,
    vertices: BufferHandle,
    #[cfg(feature = "shader-hot-reload")]
    active_source: String,
}

impl Triangle {
    pub(crate) async fn new(gpu: &mut Gpu, target: ColorFormat) -> Result<Self, GpuError> {
        let shader = gpu.create_shader(TRIANGLE_WGSL).await?;
        let pipeline = gpu
            .create_render_pipeline(RenderPipelineDesc {
                shader: shader.clone(),
                groups: Vec::new(),
                vertex_entry: "vertex_main".into(),
                fragment_entry: "fragment_main".into(),
                vertex_buffers: vec![VertexLayout {
                    stride: 8,
                    attributes: vec![VertexAttribute {
                        offset: 0,
                        location: 0,
                        format: VertexFormat::Float32x2,
                    }],
                }],
                target,
            })
            .await?;
        let vertices = gpu.create_buffer(24, BufferKind::Vertex).await?;
        let mut bytes = [0; 24];
        let positions = [-0.55_f32, -0.45, 0.55, -0.45, 0.0, 0.6];
        for (slot, coordinate) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(positions) {
            *slot = coordinate.to_ne_bytes();
        }
        gpu.write_buffers(&[BufferUpload {
            buffer: &vertices,
            offset: 0,
            bytes: &bytes,
        }])
        .await?;
        Ok(Self {
            shader,
            pipeline,
            vertices,
            #[cfg(feature = "shader-hot-reload")]
            active_source: TRIANGLE_WGSL.into(),
        })
    }

    pub(crate) fn vertex_buffer(&self) -> &BufferHandle {
        &self.vertices
    }

    pub(crate) fn draw<'a>(&'a self, buffers: &'a [&'a BufferHandle]) -> SurfaceDraw<'a> {
        SurfaceDraw {
            pipeline: &self.pipeline,
            vertex_buffers: buffers,
            groups: &[],
            vertices: 0..3,
        }
    }

    #[cfg(feature = "shader-hot-reload")]
    pub(crate) fn active_source(&self) -> &str {
        &self.active_source
    }

    pub(crate) async fn reload(&mut self, gpu: &mut Gpu, source: &str) -> Result<(), GpuError> {
        gpu.replace_shader(&self.shader, source).await?;
        #[cfg(feature = "shader-hot-reload")]
        source.clone_into(&mut self.active_source);
        Ok(())
    }
}
