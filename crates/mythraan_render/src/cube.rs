use mythraan_gpu::{
    BindGroupEntry, BindGroupHandle, Binding, BindingKind, BindingLayout, BufferHandle, BufferKind,
    BufferUpload, ColorFormat, DepthTextureHandle, FrameStatus, FrameTiming, Gpu, GpuError,
    IndexedDraw, RenderPipelineDesc, RenderPipelineHandle, Surface, VertexAttribute, VertexFormat,
    VertexLayout, Visibility,
};
use mythraan_math::{
    camera::{Camera, reversed_perspective},
    glam::{Quat, Vec2, Vec3},
    transform::Transform,
};

use crate::{cube_mesh, cube_uniform, depth_key::DepthKey};

const CUBE_WGSL: &str = include_str!("../shaders/cube.wgsl");
const CLEAR_COLOR: [f64; 4] = [0.02, 0.03, 0.04, 1.0];

pub(crate) struct DepthAttachment {
    pub(crate) key: DepthKey,
    pub(crate) handle: DepthTextureHandle,
}

pub(crate) struct Cube {
    #[cfg(feature = "shader-hot-reload")]
    shader: mythraan_gpu::ShaderHandle,
    #[cfg(feature = "shader-hot-reload")]
    pub(crate) active_source: String,
    pipeline: RenderPipelineHandle,
    vertices: BufferHandle,
    indices: BufferHandle,
    uniform: BufferHandle,
    group: BindGroupHandle,
    camera: Camera,
    pub(crate) depth: Option<DepthAttachment>,
}

impl Cube {
    pub(crate) async fn new(
        gpu: &mut Gpu,
        target: ColorFormat,
        reverse_triangles: bool,
    ) -> Result<Self, GpuError> {
        let camera = Camera::looking_at(Vec3::new(3.0, 2.0, 4.0), Vec3::ZERO, 2.0)
            .ok_or(GpuError::InvalidDescriptor("invalid cube camera pose"))?;
        let shader = gpu.create_shader(CUBE_WGSL).await?;
        let layout = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::Uniform,
                visibility: Visibility::Graphics,
            }])
            .await?;
        let pipeline = gpu
            .create_render_pipeline_with_depth(
                RenderPipelineDesc {
                    shader: shader.clone(),
                    groups: vec![layout.clone()],
                    vertex_entry: "vertex_main".into(),
                    fragment_entry: "fragment_main".into(),
                    vertex_buffers: vec![VertexLayout {
                        stride: cube_mesh::VERTEX_STRIDE,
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
                            VertexAttribute {
                                offset: 24,
                                location: 2,
                                format: VertexFormat::Float32x2,
                            },
                        ],
                    }],
                    target,
                },
                DepthKey::FORMAT,
            )
            .await?;
        let vertex_bytes = cube_mesh::vertex_bytes();
        let index_bytes = cube_mesh::index_bytes(reverse_triangles);
        let vertices = gpu
            .create_buffer(vertex_bytes.len() as u64, BufferKind::Vertex)
            .await?;
        let indices = gpu
            .create_buffer(index_bytes.len() as u64, BufferKind::Index)
            .await?;
        let capacity = cube_uniform::SIZE as u64;
        let uniform = gpu.create_buffer(capacity, BufferKind::Uniform).await?;
        gpu.reserve_frame_uploads(capacity).await?;
        let group = gpu
            .create_bind_group(
                &layout,
                &[BindGroupEntry {
                    binding: 0,
                    resource: Binding::Buffer(&uniform),
                }],
            )
            .await?;
        gpu.write_buffers(&[
            BufferUpload {
                buffer: &vertices,
                offset: 0,
                bytes: &vertex_bytes,
            },
            BufferUpload {
                buffer: &indices,
                offset: 0,
                bytes: &index_bytes,
            },
        ])
        .await?;
        Ok(Self {
            #[cfg(feature = "shader-hot-reload")]
            shader,
            #[cfg(feature = "shader-hot-reload")]
            active_source: CUBE_WGSL.into(),
            pipeline,
            vertices,
            indices,
            uniform,
            group,
            camera,
            depth: None,
        })
    }

    #[cfg(feature = "shader-hot-reload")]
    pub(crate) async fn reload(&mut self, gpu: &mut Gpu, source: &str) -> Result<(), GpuError> {
        gpu.replace_shader(&self.shader, source).await?;
        source.clone_into(&mut self.active_source);
        Ok(())
    }

    pub(crate) fn step_camera(&mut self, movement: [f32; 2], look: [f32; 2], seconds: f32) {
        self.camera
            .step(Vec2::from_array(movement), Vec2::from_array(look), seconds);
    }

    pub(crate) fn prepare_depth(
        &self,
        gpu: &mut Gpu,
        size: [u32; 2],
    ) -> Result<Option<DepthAttachment>, GpuError> {
        let previous = self.depth.as_ref().map(|depth| depth.key);
        let Some(key) = DepthKey::replacement(previous, size) else {
            return Ok(None);
        };
        let handle = gpu.create_depth_texture(size, key.format)?;
        Ok(Some(DepthAttachment { key, handle }))
    }

    pub(crate) fn draw(
        &self,
        gpu: &mut Gpu,
        surface: &mut Surface,
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        let depth = self.depth.as_ref().ok_or(GpuError::UnconfiguredSurface)?;
        let matrices = self.matrices(depth.key.size)?;
        gpu.draw_indexed_surface(
            surface,
            CLEAR_COLOR,
            self.draw_call(depth, &[&self.vertices], &[&self.group], &matrices),
            measure_completion,
        )
    }

    #[cfg(test)]
    pub(crate) async fn capture(
        &self,
        gpu: &mut Gpu,
        target: &mythraan_gpu::TextureHandle,
        size: [u32; 2],
    ) -> Result<Vec<u8>, GpuError> {
        let depth = self
            .depth
            .as_ref()
            .ok_or(GpuError::InvalidDescriptor("cube capture needs depth"))?;
        let matrices = self.matrices(size)?;
        gpu.capture_indexed_rgba8(
            target,
            CLEAR_COLOR,
            self.draw_call(depth, &[&self.vertices], &[&self.group], &matrices),
        )
        .await
    }

    fn matrices(&self, [width, height]: [u32; 2]) -> Result<[u8; cube_uniform::SIZE], GpuError> {
        let model = Transform {
            rotation: Quat::from_rotation_y(15.0_f32.to_radians()),
            ..Transform::IDENTITY
        }
        .to_matrix();
        let projection =
            reversed_perspective(60.0_f32.to_radians(), width as f32 / height as f32, 0.1)
                .ok_or(GpuError::InvalidDescriptor("invalid cube projection"))?;
        Ok(cube_uniform::encode([
            model,
            self.camera.view(),
            projection,
        ]))
    }

    fn draw_call<'a>(
        &'a self,
        depth: &'a DepthAttachment,
        vertices: &'a [&'a BufferHandle],
        groups: &'a [&'a BindGroupHandle],
        matrices: &'a [u8],
    ) -> IndexedDraw<'a> {
        IndexedDraw {
            pipeline: &self.pipeline,
            vertex_buffers: vertices,
            groups,
            index_buffer: &self.indices,
            indices: 0..cube_mesh::INDEX_COUNT,
            depth: &depth.handle,
            uniform: Some(BufferUpload {
                buffer: &self.uniform,
                offset: 0,
                bytes: matrices,
            }),
        }
    }
}
