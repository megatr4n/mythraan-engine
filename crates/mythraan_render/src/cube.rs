use mythraan_gpu::{
    BindGroupEntry, BindGroupHandle, Binding, BindingKind, BindingLayout, BufferHandle, BufferKind,
    BufferUpload, ColorFormat, DepthTextureHandle, FrameStatus, FrameTiming, Gpu, GpuError,
    IndexedDraw, IndexedPass, RenderPipelineDesc, RenderPipelineHandle, Surface, VertexAttribute,
    VertexFormat, VertexLayout, Visibility,
};
use mythraan_math::{
    camera::{Camera, reversed_perspective},
    glam::{Mat4, Quat, Vec2, Vec3},
    transform::Transform,
};

use crate::{
    cube_lighting, cube_mesh, cube_uniform,
    graph::{
        Desc, Format, Origin, Plan, Store, TextureUse,
        frame::{DEPTH_FORMAT, FrameKey},
    },
};

#[derive(Clone, Copy)]
pub(crate) enum CubeMode {
    Debug,
    Lit,
}

impl CubeMode {
    const fn shader(self) -> &'static str {
        match self {
            Self::Debug => include_str!("../shaders/cube.wgsl"),
            Self::Lit => include_str!("../shaders/cube_lit.wgsl"),
        }
    }

    #[cfg(feature = "shader-hot-reload")]
    pub(crate) const fn shader_file(self) -> &'static str {
        match self {
            Self::Debug => "cube.wgsl",
            Self::Lit => "cube_lit.wgsl",
        }
    }

    const fn clear_color(self) -> [f64; 4] {
        match self {
            Self::Debug => [0.02, 0.03, 0.04, 1.0],
            Self::Lit => [0.040, 0.054, 0.070, 1.0],
        }
    }

    fn check_target(self, target: ColorFormat) -> Result<(), GpuError> {
        match (self, target) {
            (Self::Lit, ColorFormat::Rgba8 | ColorFormat::Bgra8) => {
                Err(GpuError::Unsupported("sRGB color target for the lit cube"))
            }
            _ => Ok(()),
        }
    }
}

struct Lit {
    material: BindGroupHandle,
    light: [[f32; 4]; 2],
}

enum FrameUniform {
    Debug([u8; cube_uniform::SIZE]),
    Lit([u8; cube_uniform::LIT_SIZE]),
}

impl FrameUniform {
    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Debug(bytes) => bytes,
            Self::Lit(bytes) => bytes,
        }
    }
}

pub(crate) struct CubeGraph {
    key: FrameKey,
    declaration: crate::graph::Graph,
    plan: Plan,
    pub(crate) depth: DepthTextureHandle,
}

pub(crate) struct Cube {
    #[cfg(feature = "shader-hot-reload")]
    shader: mythraan_gpu::ShaderHandle,
    #[cfg(feature = "shader-hot-reload")]
    pub(crate) active_source: String,
    pub(crate) mode: CubeMode,
    pipeline: RenderPipelineHandle,
    vertices: BufferHandle,
    indices: BufferHandle,
    uniform: BufferHandle,
    group: BindGroupHandle,
    lit: Option<Lit>,
    camera: Camera,
    target: ColorFormat,
    pub(crate) graph: Option<CubeGraph>,
}

impl Cube {
    pub(crate) async fn new(
        gpu: &mut Gpu,
        target: ColorFormat,
        reverse_triangles: bool,
        mode: CubeMode,
    ) -> Result<Self, GpuError> {
        mode.check_target(target)?;
        let camera = Camera::looking_at(Vec3::new(3.0, 2.0, 4.0), Vec3::ZERO, 2.0)
            .ok_or(GpuError::InvalidDescriptor("invalid cube camera pose"))?;
        let shader = gpu.create_shader(mode.shader()).await?;
        let layout = gpu
            .create_bind_group_layout(&[BindingLayout {
                binding: 0,
                kind: BindingKind::Uniform,
                visibility: Visibility::Graphics,
            }])
            .await?;
        let mut layouts = vec![layout.clone()];
        let lit = if matches!(mode, CubeMode::Lit) {
            let bytes = cube_uniform::encode_vec4(cube_lighting::BASE);
            let buffer = gpu
                .create_buffer(bytes.len() as u64, BufferKind::Uniform)
                .await?;
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &bytes,
            }])
            .await?;
            let group = gpu
                .create_bind_group(
                    &layout,
                    &[BindGroupEntry {
                        binding: 0,
                        resource: Binding::Buffer(&buffer),
                    }],
                )
                .await?;
            layouts.push(layout.clone());
            Some(Lit {
                material: group,
                light: cube_lighting::light_uniforms(),
            })
        } else {
            None
        };
        let pipeline = gpu
            .create_render_pipeline_with_depth(
                RenderPipelineDesc {
                    shader: shader.clone(),
                    groups: layouts,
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
                DEPTH_FORMAT,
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
        let capacity = match mode {
            CubeMode::Debug => cube_uniform::SIZE,
            CubeMode::Lit => cube_uniform::LIT_SIZE,
        } as u64;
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
            active_source: mode.shader().into(),
            mode,
            pipeline,
            vertices,
            indices,
            uniform,
            group,
            lit,
            camera,
            target,
            graph: None,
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

    pub(crate) fn prepare_graph(
        &self,
        gpu: &mut Gpu,
        size: [u32; 2],
        output: TextureUse,
    ) -> Result<Option<CubeGraph>, GpuError> {
        let key = FrameKey {
            size,
            target: self.target,
            output,
        };
        if size.contains(&0) {
            return Ok(None);
        }
        let frame_bytes = if self.lit.is_some() {
            cube_uniform::LIT_SIZE
        } else {
            cube_uniform::SIZE
        };
        let invalid_graph = |_| GpuError::InvalidDescriptor("invalid cube render graph");
        let (declaration, operation) = key
            .declare_cube(
                [
                    cube_mesh::VERTEX_BYTES as u64,
                    u64::from(cube_mesh::INDEX_COUNT) * 2,
                    frame_bytes as u64,
                ],
                self.lit
                    .as_ref()
                    .map(|_| cube_uniform::MATERIAL_SIZE as u64),
            )
            .map_err(invalid_graph)?;
        let current = self
            .graph
            .as_ref()
            .map(|graph| (graph.key, &graph.declaration));
        let replacement = key.replace_with(current, &declaration, |key| {
            let plan = key
                .compile_cube(&declaration, &operation)
                .map_err(invalid_graph)?;
            let unsupported = || GpuError::InvalidDescriptor("unsupported cube graph pass");
            let mut attachment = None;
            plan.visit(|index, pass| {
                let [color, depth] = pass.writes.as_slice() else {
                    return Err(unsupported());
                };
                let color = plan
                    .resource_at(color.access, index)
                    .ok_or_else(unsupported)?;
                let z = plan
                    .resource_at(depth.access, index)
                    .ok_or_else(unsupported)?;
                let Desc::Texture(desc) = z.desc else {
                    return Err(unsupported());
                };
                let Format::Depth(format) = desc.format else {
                    return Err(unsupported());
                };
                if attachment.is_some()
                    || color.origin != Origin::Output
                    || z.origin != Origin::Transient
                    || desc.samples != 1
                    || desc.usage != TextureUse::DEPTH
                    || depth.store != Store::Discard
                {
                    return Err(unsupported());
                }
                attachment = Some((desc.dimensions(key.size), format));
                Ok(())
            })?;
            let (extent, format) = attachment.ok_or_else(unsupported)?;
            let depth = gpu.create_depth_texture(extent, format)?;
            Ok::<_, GpuError>((plan, depth))
        })?;
        Ok(replacement.map(|(plan, depth)| CubeGraph {
            key,
            declaration,
            plan,
            depth,
        }))
    }

    pub(crate) fn draw(
        &self,
        gpu: &mut Gpu,
        surface: &mut Surface,
        measure_completion: bool,
    ) -> Result<(FrameStatus, Option<FrameTiming>), GpuError> {
        let graph = self.graph.as_ref().ok_or(GpuError::UnconfiguredSurface)?;
        let uniform = self.frame_uniform(graph.key.size)?;
        let (groups, count) = self.bind_groups();
        let vertices = [&self.vertices];
        let pass = self.graph_pass(graph, &vertices, &groups[..count], uniform.as_bytes())?;
        gpu.draw_indexed_passes(surface, &[pass], measure_completion)
    }

    #[cfg(test)]
    pub(crate) async fn capture(
        &self,
        gpu: &mut Gpu,
        target: &mythraan_gpu::TextureHandle,
        size: [u32; 2],
    ) -> Result<Vec<u8>, GpuError> {
        let graph = self
            .graph
            .as_ref()
            .filter(|graph| graph.key.size == size && graph.key.output == TextureUse::COPY_SRC)
            .ok_or(GpuError::InvalidDescriptor(
                "cube capture needs an offscreen graph",
            ))?;
        let uniform = self.frame_uniform(size)?;
        let (groups, count) = self.bind_groups();
        let vertices = [&self.vertices];
        let pass = self.graph_pass(graph, &vertices, &groups[..count], uniform.as_bytes())?;
        gpu.capture_indexed_passes_rgba8(target, &[pass]).await
    }

    fn bind_groups(&self) -> ([&BindGroupHandle; 2], usize) {
        match &self.lit {
            Some(lit) => ([&self.group, &lit.material], 2),
            None => ([&self.group; 2], 1),
        }
    }

    fn frame_uniform(&self, size: [u32; 2]) -> Result<FrameUniform, GpuError> {
        let matrices = self.matrices(size)?;
        Ok(match &self.lit {
            Some(lit) => FrameUniform::Lit(cube_uniform::encode_lit(matrices, lit.light)),
            None => FrameUniform::Debug(cube_uniform::encode(matrices)),
        })
    }

    fn matrices(&self, [width, height]: [u32; 2]) -> Result<[Mat4; 3], GpuError> {
        let model = Transform {
            rotation: Quat::from_rotation_y(15.0_f32.to_radians()),
            ..Transform::IDENTITY
        }
        .to_matrix();
        let projection =
            reversed_perspective(60.0_f32.to_radians(), width as f32 / height as f32, 0.1)
                .ok_or(GpuError::InvalidDescriptor("invalid cube projection"))?;
        Ok([model, self.camera.view(), projection])
    }

    fn graph_pass<'a>(
        &'a self,
        graph: &'a CubeGraph,
        vertices: &'a [&'a BufferHandle],
        groups: &'a [&'a BindGroupHandle],
        matrices: &'a [u8],
    ) -> Result<IndexedPass<'a>, GpuError> {
        let mut scratch = [None];
        graph.plan.encode_into(
            &mut scratch,
            GpuError::InvalidDescriptor("one cube pass is required"),
            |pass| {
                if pass.name != "cube" {
                    return Err(GpuError::InvalidDescriptor(
                        "unsupported cube graph operation",
                    ));
                }
                Ok(Some(IndexedPass {
                    color: None,
                    clear: self.mode.clear_color(),
                    draw: IndexedDraw {
                        pipeline: &self.pipeline,
                        vertex_buffers: vertices,
                        groups,
                        index_buffer: &self.indices,
                        indices: 0..cube_mesh::INDEX_COUNT,
                        depth: &graph.depth,
                        uniform: Some(BufferUpload {
                            buffer: &self.uniform,
                            offset: 0,
                            bytes: matrices,
                        }),
                    },
                }))
            },
        )?;
        let [pass] = scratch;
        pass.ok_or(GpuError::InvalidDescriptor("cube pass was not encoded"))
    }
}

#[cfg(test)]
mod tests;
