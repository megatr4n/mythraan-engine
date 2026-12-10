use std::{collections::HashMap, sync::Arc};

use mythraan_assets::{DecodedTexture, TextureFilter, TextureRole, TextureSampler, TextureWrap};
use mythraan_gpu::{
    BindGroupEntry, BindGroupHandle, BindGroupLayoutHandle, Binding, BindingKind, BindingLayout,
    BufferHandle, BufferKind, BufferUpload, ColorFormat, ColorSamplerDesc, DepthFormat, Gpu,
    GpuError, RenderPipelineDesc, RenderPipelineHandle, ResourceScope, SamplerAddress,
    SamplerHandle, Sampling, ScopedResource, TextureHandle, TextureKind, VertexAttribute,
    VertexFormat, VertexLayout, Visibility,
};

use super::{Mesh, SceneResources, components::SceneMaterial};

pub(super) const GLOBAL_BYTES: usize = 192;
pub(super) const MATERIAL_BYTES: usize = 32;
pub(super) type MaterialImage = ([u32; 2], ColorFormat);

pub(super) struct GpuMesh {
    pub(super) vertices: BufferHandle,
    pub(super) indices: BufferHandle,
    pub(super) vertex_bytes: u64,
    pub(super) index_count: u32,
    _ownership: ResourceScope,
}

impl GpuMesh {
    pub(super) fn validate(mesh: &Mesh) -> Result<u32, GpuError> {
        if mesh.vertices.is_empty()
            || !mesh.vertices.len().is_multiple_of(32)
            || mesh.indices.is_empty()
            || !mesh.indices.len().is_multiple_of(6)
        {
            return Err(GpuError::InvalidDescriptor(
                "invalid scene mesh vertex or index size",
            ));
        }
        u32::try_from(mesh.indices.len() / 2)
            .map_err(|_| GpuError::InvalidDescriptor("scene mesh exceeds the index range"))
    }

    pub(super) async fn upload(gpu: &mut Gpu, mesh: &Mesh) -> Result<Self, GpuError> {
        let mut ownership = gpu.resource_scope()?;
        let index_count = Self::validate(mesh)?;
        let vertices = gpu
            .create_buffer(mesh.vertices.len() as u64, BufferKind::Vertex)
            .await?;
        ownership.track(ScopedResource::Buffer(vertices.clone()));
        // GPU copies require four-byte alignment.
        let mut index_bytes = mesh.indices.to_vec();
        index_bytes.resize(index_bytes.len().next_multiple_of(4), 0);
        let indices = gpu
            .create_buffer(index_bytes.len() as u64, BufferKind::Index)
            .await?;
        ownership.track(ScopedResource::Buffer(indices.clone()));
        gpu.write_buffers(&[
            BufferUpload {
                buffer: &vertices,
                offset: 0,
                bytes: &mesh.vertices,
            },
            BufferUpload {
                buffer: &indices,
                offset: 0,
                bytes: &index_bytes,
            },
        ])
        .await?;
        Ok(Self {
            vertices,
            indices,
            index_count,
            vertex_bytes: mesh.vertices.len() as u64,
            _ownership: ownership,
        })
    }
}

pub(super) struct SceneGpu {
    pub(super) hdr_display: Option<ColorFormat>,
    pub(super) environment: Option<std::sync::Arc<super::EnvironmentGpu>>,
    pub(super) shadow: Option<super::shadow_resources::ShadowResources>,
    pub(super) material_layout: BindGroupLayoutHandle,
    pub(super) meshes: Vec<Option<GpuMesh>>,
    pub(super) materials: Vec<Option<BindGroupHandle>>,
    pub(super) material_images: Vec<MaterialImage>,
    pub(super) surface_fallback: (TextureHandle, SamplerHandle),
    pub(super) globals: BufferHandle,
    pub(super) frame: BindGroupHandle,
    pub(super) object_layout: BindGroupLayoutHandle,
    pub(super) pipeline: RenderPipelineHandle,
    pub(super) model_ownership: Vec<ResourceScope>,
    pub(super) ownership: ResourceScope,
}

impl SceneGpu {
    pub(super) async fn new(
        gpu: &mut Gpu,
        resources: &SceneResources,
        target: ColorFormat,
    ) -> Result<Self, GpuError> {
        let mut ownership = gpu.resource_scope()?;
        let uniform_layout = layout(gpu, BindingKind::Uniform).await?;
        ownership.track(ScopedResource::BindGroupLayout(uniform_layout.clone()));
        let material_layout = gpu
            .create_uncached_bind_group_layout(&[
                binding(0, BindingKind::Uniform),
                binding(1, BindingKind::Texture),
                binding(2, BindingKind::Sampler),
                binding(3, BindingKind::Texture),
                binding(4, BindingKind::Sampler),
            ])
            .await?;
        ownership.track(ScopedResource::BindGroupLayout(material_layout.clone()));
        let object_layout = layout(gpu, BindingKind::StorageReadOnly).await?;
        ownership.track(ScopedResource::BindGroupLayout(object_layout.clone()));
        let globals = gpu
            .create_buffer(GLOBAL_BYTES as u64, BufferKind::Uniform)
            .await?;
        ownership.track(ScopedResource::Buffer(globals.clone()));
        let frame = make_group(gpu, &uniform_layout, &globals).await?;
        ownership.track(ScopedResource::BindGroup(frame.clone()));
        let shader = gpu
            .create_shader(concat!(
                include_str!("../../shaders/scene_lit.wgsl"),
                "\n",
                include_str!("../../shaders/scene_fog.wgsl"),
                "\n",
                include_str!("../../shaders/scene_pbr.wgsl"),
                "\n",
                include_str!("../../shaders/scene_pbr_ambient.wgsl"),
            ))
            .await?;
        ownership.track(ScopedResource::Shader(shader.clone()));
        let pipeline = gpu
            .create_render_pipeline_with_depth(
                RenderPipelineDesc {
                    shader,
                    groups: vec![
                        uniform_layout,
                        material_layout.clone(),
                        object_layout.clone(),
                    ],
                    vertex_entry: "vertex_main".into(),
                    fragment_entry: "fragment_main".into(),
                    vertex_buffers: vec![opaque_vertex_layout()],
                    target,
                },
                DepthFormat::Depth32Float,
            )
            .await?;
        ownership.track(ScopedResource::RenderPipeline(pipeline.clone()));
        let mut meshes = Vec::new();
        for (slot, mesh) in resources.meshes() {
            let mesh = GpuMesh::upload(gpu, mesh).await?;
            meshes.resize_with(slot + 1, || None);
            if let Some(entry) = meshes.get_mut(slot) {
                *entry = Some(mesh);
            }
        }
        let white =
            upload_image(gpu, &mut ownership, [1; 2], &[255; 4], ColorFormat::Rgba8).await?;
        let nearest_desc = ColorSamplerDesc::clamped(Sampling::Nearest);
        let nearest = gpu.create_color_sampler(nearest_desc).await?;
        ownership.track(ScopedResource::Sampler(nearest.clone()));
        let surface_fallback = (white, nearest);
        let mut uploads = MaterialUploads::new(surface_fallback.clone());
        uploads.extents.push(([1; 2], ColorFormat::Rgba8));
        let mut materials = Vec::new();
        for (slot, material) in resources.materials() {
            let group = uploads
                .upload(gpu, &mut ownership, &material_layout, material)
                .await?;
            materials.resize_with(slot + 1, || None);
            if let Some(entry) = materials.get_mut(slot) {
                *entry = Some(group);
            }
        }
        Ok(Self {
            hdr_display: None,
            environment: None,
            shadow: None,
            material_layout,
            meshes,
            materials,
            material_images: uploads.extents,
            surface_fallback,
            globals,
            frame,
            object_layout,
            pipeline,
            model_ownership: Vec::new(),
            ownership,
        })
    }
}

pub(super) fn opaque_vertex_layout() -> VertexLayout {
    VertexLayout {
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
            VertexAttribute {
                offset: 24,
                location: 2,
                format: VertexFormat::Float32x2,
            },
        ],
    }
}

fn binding(binding: u32, kind: BindingKind) -> BindingLayout {
    BindingLayout {
        binding,
        kind,
        visibility: Visibility::Graphics,
    }
}

async fn layout(gpu: &mut Gpu, kind: BindingKind) -> Result<BindGroupLayoutHandle, GpuError> {
    gpu.create_uncached_bind_group_layout(&[binding(0, kind)])
        .await
}

pub(super) struct MaterialUploads {
    // The borrowed scene catalog keeps the Arc allocations live through setup.
    images: HashMap<Option<usize>, TextureHandle>,
    samplers: HashMap<ColorSamplerDesc, SamplerHandle>,
    surface_fallback: (TextureHandle, SamplerHandle),
    pub(super) extents: Vec<MaterialImage>,
}

impl MaterialUploads {
    pub(super) fn new(surface_fallback: (TextureHandle, SamplerHandle)) -> Self {
        let samplers = HashMap::from([(
            ColorSamplerDesc::clamped(Sampling::Nearest),
            surface_fallback.1.clone(),
        )]);
        Self {
            images: HashMap::new(),
            samplers,
            surface_fallback,
            extents: Vec::new(),
        }
    }

    pub(super) async fn upload(
        &mut self,
        gpu: &mut Gpu,
        ownership: &mut ResourceScope,
        layout: &BindGroupLayoutHandle,
        material: &SceneMaterial,
    ) -> Result<BindGroupHandle, GpuError> {
        let base = material
            .texture
            .as_ref()
            .map(|image| (&image.pixels, image.sampler));
        let (texture, sampler) = self
            .bindings(gpu, ownership, base, ColorFormat::Rgba8Srgb)
            .await?;
        let (surface_texture, surface_sampler) = if let Some(image) = material
            .surface
            .as_ref()
            .and_then(|surface| surface.texture.as_ref())
        {
            self.bindings(
                gpu,
                ownership,
                Some((&image.pixels, image.sampler)),
                ColorFormat::Rgba8,
            )
            .await?
        } else {
            self.surface_fallback.clone()
        };
        let buffer = gpu
            .create_buffer(MATERIAL_BYTES as u64, BufferKind::Uniform)
            .await?;
        ownership.track(ScopedResource::Buffer(buffer.clone()));
        gpu.write_buffers(&[BufferUpload {
            buffer: &buffer,
            offset: 0,
            bytes: &pack_material(material),
        }])
        .await?;
        let group = gpu
            .create_bind_group(
                layout,
                &[
                    BindGroupEntry {
                        binding: 0,
                        resource: Binding::Buffer(&buffer),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: Binding::Texture(&texture),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: Binding::Sampler(&sampler),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: Binding::Texture(&surface_texture),
                    },
                    BindGroupEntry {
                        binding: 4,
                        resource: Binding::Sampler(&surface_sampler),
                    },
                ],
            )
            .await?;
        ownership.track(ScopedResource::BindGroup(group.clone()));
        Ok(group)
    }

    async fn bindings(
        &mut self,
        gpu: &mut Gpu,
        ownership: &mut ResourceScope,
        image: Option<(&Arc<DecodedTexture>, TextureSampler)>,
        format: ColorFormat,
    ) -> Result<(TextureHandle, SamplerHandle), GpuError> {
        let (key, extent, bytes, desc) = if let Some((image, sampler)) = image {
            match (format, image.role()) {
                (ColorFormat::Rgba8Srgb, TextureRole::Srgb)
                | (ColorFormat::Rgba8, TextureRole::Linear) => (),
                (ColorFormat::Rgba8Srgb, _) => {
                    return Err(GpuError::InvalidDescriptor("base color image must be sRGB"));
                }
                _ => {
                    return Err(GpuError::InvalidDescriptor(
                        "metallic-roughness image must be linear",
                    ));
                }
            }
            (
                Some(Arc::as_ptr(image).addr()),
                image.extent(),
                image.rgba8(),
                color_sampler(sampler),
            )
        } else {
            (
                None,
                [1; 2],
                &[255; 4][..],
                ColorSamplerDesc::clamped(Sampling::Nearest),
            )
        };

        let texture = if let Some(texture) = self.images.get(&key) {
            texture.clone()
        } else {
            let texture = upload_image(gpu, ownership, extent, bytes, format).await?;
            self.images.insert(key, texture.clone());
            self.extents.push((extent, format));
            texture
        };
        let sampler = if let Some(sampler) = self.samplers.get(&desc) {
            sampler.clone()
        } else {
            let sampler = gpu.create_color_sampler(desc).await?;
            ownership.track(ScopedResource::Sampler(sampler.clone()));
            self.samplers.insert(desc, sampler.clone());
            sampler
        };
        Ok((texture, sampler))
    }
}

fn pack_material(material: &SceneMaterial) -> [u8; MATERIAL_BYTES] {
    let surface = material.surface.as_ref().map_or([0.0; 4], |surface| {
        [surface.metallic, surface.roughness, 1.0, 0.0]
    });
    let mut bytes = [0; MATERIAL_BYTES];
    let (base, factors) = bytes.split_at_mut(16);
    base.copy_from_slice(&crate::cube_uniform::encode_vec4(material.color.base));
    factors.copy_from_slice(&crate::cube_uniform::encode_vec4(surface));
    bytes
}

fn color_sampler(sampler: TextureSampler) -> ColorSamplerDesc {
    let filter = |value| match value {
        TextureFilter::Nearest => Sampling::Nearest,
        TextureFilter::Linear => Sampling::Linear,
    };
    ColorSamplerDesc {
        address: sampler.wrap.map(|mode| match mode {
            TextureWrap::ClampToEdge => SamplerAddress::ClampToEdge,
            TextureWrap::Repeat => SamplerAddress::Repeat,
            TextureWrap::MirroredRepeat => SamplerAddress::MirroredRepeat,
        }),
        min_filter: filter(sampler.min_filter),
        mag_filter: filter(sampler.mag_filter),
    }
}

async fn upload_image(
    gpu: &mut Gpu,
    ownership: &mut ResourceScope,
    extent: [u32; 2],
    rgba8: &[u8],
    format: ColorFormat,
) -> Result<TextureHandle, GpuError> {
    let texture = gpu
        .create_texture(extent, format, TextureKind::Sampled)
        .await?;
    ownership.track(ScopedResource::Texture(texture.clone()));
    gpu.write_texture(&texture, rgba8).await?;
    Ok(texture)
}

pub(super) async fn make_group(
    gpu: &mut Gpu,
    layout: &BindGroupLayoutHandle,
    buffer: &BufferHandle,
) -> Result<BindGroupHandle, GpuError> {
    gpu.create_bind_group(
        layout,
        &[BindGroupEntry {
            binding: 0,
            resource: Binding::Buffer(buffer),
        }],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbr_uniform_matches_wgsl_group_one_offsets() {
        let mut material = SceneMaterial {
            color: super::super::Material {
                base: [0.2, 0.4, 0.6, 1.0],
            },
            texture: None,
            surface: None,
        };
        assert_eq!(pack_material(&material)[16..], [0; 16]);
        material.surface = Some(mythraan_assets::MetallicRoughness {
            metallic: 0.75,
            roughness: 0.125,
            texture: None,
        });
        let bytes = pack_material(&material);
        let encoded: [f32; 8] =
            std::array::from_fn(|index| f32::from_le_bytes(bytes.as_chunks::<4>().0[index]));
        assert_eq!(encoded, [0.2, 0.4, 0.6, 1.0, 0.75, 0.125, 1.0, 0.0]);
    }
    use crate::scene::{SceneOptions, SceneRenderer};
    use mythraan_ecs::World;
    use mythraan_math::{camera::Camera, glam::Vec3, transform::Transform};

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn registers_a_mesh_after_the_first_capture_and_keeps_the_old_graph_on_bad_upload() {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await.unwrap();
            let extent = [48, 48];
            let target = gpu.create_readback_target(extent).await.unwrap();
            let mut resources = SceneResources::default();
            let original = resources.insert_mesh(Mesh::unit_cube());
            let material = resources.insert_material(super::super::Material {
                base: [0.5, 0.5, 0.5, 1.0],
            });
            let mut scene = SceneRenderer::new(&mut gpu, resources, ColorFormat::Rgba8Srgb)
                .await
                .unwrap();
            let mut world = World::new();
            let entity = world.spawn().unwrap();
            world.insert(entity, original).unwrap();
            world.insert(entity, material).unwrap();
            world.insert(entity, Transform::IDENTITY).unwrap();
            world.propagate_transforms().unwrap();
            let camera = Camera::looking_at(Vec3::splat(3.0), Vec3::ZERO, 1.0).unwrap();
            let options = SceneOptions::default();
            let (before, _) = scene
                .capture(&mut gpu, &target, &world, extent, camera, options)
                .await
                .unwrap();

            let mut invalid = Mesh::unit_cube();
            invalid.indices = Box::new([]);
            assert!(scene.register_mesh(&mut gpu, invalid).await.is_err());
            let (after_rejection, _) = scene
                .capture(&mut gpu, &target, &world, extent, camera, options)
                .await
                .unwrap();
            assert_eq!(after_rejection, before);

            let mut larger = Mesh::unit_cube();
            larger.vertices = larger.vertices.repeat(2).into_boxed_slice();
            let registered = scene.register_mesh(&mut gpu, larger).await.unwrap();
            world.insert(entity, registered).unwrap();
            let (after_registration, _) = scene
                .capture(&mut gpu, &target, &world, extent, camera, options)
                .await
                .unwrap();
            assert_eq!(after_registration, before);
        });
    }
}
