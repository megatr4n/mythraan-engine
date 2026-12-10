use mythraan_gpu::{
    ColorFormat, DepthFormat, DepthTextureHandle, Gpu, GpuError, ResourceScope, ScopedResource,
    TextureHandle,
};

use crate::graph::{
    Access, BufferDesc, BufferUse, Extent, Format, Graph, GraphError, Origin, Pass, Plan, Store,
    TextureDesc, TextureUse, Write,
};

use super::gpu_data::{GLOBAL_BYTES, GpuMesh, MATERIAL_BYTES, MaterialImage, SceneGpu};
use super::shadow_resources::ShadowResources;

pub(super) struct SceneGraph {
    pub(super) size: [u32; 2],
    pub(super) output: TextureUse,
    pub(super) depth: DepthTextureHandle,
    pub(super) multisampled_color: Option<TextureHandle>,
    pub(super) plan: Plan,
    _ownership: ResourceScope,
}

pub(super) struct GraphCatalog<'a> {
    pub(super) active: &'a SceneGpu,
    // Every added mesh has one additional material group.
    pub(super) meshes: &'a [GpuMesh],
    pub(super) images: &'a [MaterialImage],
}

impl SceneGraph {
    pub(super) async fn new(
        gpu: &mut Gpu,
        catalog: &SceneGpu,
        object_bytes: u64,
        size: [u32; 2],
        color: ColorFormat,
        output: TextureUse,
        shadow: Option<&ShadowResources>,
    ) -> Result<Self, GpuError> {
        Self::from_catalog(
            gpu,
            GraphCatalog {
                active: catalog,
                meshes: &[],
                images: &[],
            },
            object_bytes,
            size,
            color,
            output,
            shadow,
        )
        .await
    }

    pub(super) async fn from_catalog(
        gpu: &mut Gpu,
        catalog: GraphCatalog<'_>,
        object_bytes: u64,
        size: [u32; 2],
        color: ColorFormat,
        output: TextureUse,
        shadow: Option<&ShadowResources>,
    ) -> Result<Self, GpuError> {
        let meshes = catalog
            .active
            .meshes
            .iter()
            .flatten()
            .chain(catalog.meshes)
            .map(|mesh| (mesh.vertex_bytes, u64::from(mesh.index_count) * 2));
        let materials = catalog.active.materials.iter().flatten().count() + catalog.meshes.len();
        let material_images = catalog.active.material_images.iter().chain(catalog.images);
        let invalid = |_| GpuError::InvalidDescriptor("invalid instance graph");
        let msaa4 = shadow.is_some_and(ShadowResources::msaa4);
        let (mut graph, mut operation) = Self::declare(
            meshes,
            materials,
            material_images,
            object_bytes,
            color,
            output,
            msaa4,
        )
        .map_err(invalid)?;
        let writer = shadow.map(|s| Self::add_shadow(&mut graph, &mut operation, s.resolution));
        graph.add_pass(operation.clone());
        if let Some(pass) = &writer {
            graph.add_pass(pass.clone());
        }
        let plan = Self::compile(&graph, &operation, writer.as_ref(), size).map_err(invalid)?;
        let mut ownership = gpu.resource_scope()?;
        let multisampled_color = if msaa4 {
            let attachment = gpu.create_color_msaa4(size, color).await?;
            ownership.track(ScopedResource::Texture(attachment.clone()));
            Some(attachment)
        } else {
            None
        };
        let depth = if msaa4 {
            gpu.create_depth_msaa4(size, DepthFormat::Depth32Float)?
        } else {
            gpu.create_depth_texture(size, DepthFormat::Depth32Float)?
        };
        ownership.track(ScopedResource::DepthTexture(depth.clone()));
        Ok(Self {
            size,
            output,
            depth,
            multisampled_color,
            plan,
            _ownership: ownership,
        })
    }

    fn add_shadow(graph: &mut Graph, main: &mut Pass, resolution: u32) -> Pass {
        let map = graph.texture(
            "directional shadow",
            Origin::Transient,
            TextureDesc {
                extent: Extent::Fixed([resolution; 2]),
                format: Format::Depth(DepthFormat::Depth32Float),
                samples: 1,
                usage: TextureUse::DEPTH.also(TextureUse::SAMPLED),
            },
        );
        let light = Access::Buffer(
            graph.buffer(
                "light projection",
                Origin::Input,
                BufferDesc {
                    bytes: 80,
                    usage: BufferUse::UNIFORM.also(BufferUse::COPY_DST),
                },
            ),
            BufferUse::UNIFORM,
        );
        let mut reads: Vec<_> = Self::caster_buffers(main).collect();
        reads.push(light);
        main.reads
            .extend([light, Access::Texture(map, TextureUse::SAMPLED)]);
        Pass {
            name: "directional shadow",
            reads,
            writes: vec![Write {
                access: Access::Texture(map, TextureUse::DEPTH),
                load: false,
                store: Store::Keep,
            }],
        }
    }

    fn compile(
        graph: &Graph,
        operation: &Pass,
        writer: Option<&Pass>,
        size: [u32; 2],
    ) -> Result<Plan, GraphError> {
        let plan = graph.compile(size)?;
        if let Some(writer) = writer {
            Self::validate_shadow_accesses(operation, writer)?;
        }
        plan.validate_operations(
            writer.into_iter().chain(std::iter::once(operation)),
            operation.name,
        )?;
        Ok(plan)
    }

    fn caster_buffers(main: &Pass) -> impl Iterator<Item = Access> + '_ {
        main.reads.iter().copied().filter(|access| {
            matches!(
                access,
                Access::Buffer(_, BufferUse::STORAGE | BufferUse::VERTEX | BufferUse::INDEX)
            )
        })
    }

    fn validate_shadow_accesses(main: &Pass, writer: &Pass) -> Result<(), GraphError> {
        let mismatch = || GraphError::InvalidOperation(writer.name);
        let [
            ..,
            light @ Access::Buffer(_, BufferUse::UNIFORM),
            Access::Texture(map, TextureUse::SAMPLED),
        ] = main.reads.as_slice()
        else {
            return Err(mismatch());
        };
        // A graph ID has a single immutable descriptor used by both passes.
        let expected_write = Write {
            access: Access::Texture(*map, TextureUse::DEPTH),
            load: false,
            store: Store::Keep,
        };
        if writer.writes != [expected_write]
            || !Self::caster_buffers(main)
                .chain(std::iter::once(*light))
                .eq(writer.reads.iter().copied())
        {
            return Err(mismatch());
        }
        Ok(())
    }

    fn declare<'a>(
        meshes: impl Iterator<Item = (u64, u64)>,
        materials: usize,
        material_images: impl IntoIterator<Item = &'a MaterialImage>,
        object_bytes: u64,
        color: ColorFormat,
        output: TextureUse,
        msaa4: bool,
    ) -> Result<(Graph, Pass), GraphError> {
        let mut graph = Graph::new()?;
        let output_write = if msaa4 {
            TextureUse::RESOLVE
        } else {
            TextureUse::COLOR
        };
        let format = Format::Color(color);
        let target = graph.texture(
            "scene output",
            Origin::Output,
            TextureDesc {
                extent: Extent::Drawable,
                format,
                samples: 1,
                usage: output_write.also(output),
            },
        );
        let depths = graph.texture(
            "scene depth",
            Origin::Transient,
            TextureDesc {
                extent: Extent::Drawable,
                format: Format::Depth(DepthFormat::Depth32Float),
                samples: if msaa4 { 4 } else { 1 },
                usage: TextureUse::DEPTH,
            },
        );
        let mut read = |name, bytes, usage: BufferUse| {
            Access::Buffer(
                graph.buffer(
                    name,
                    Origin::Input,
                    BufferDesc {
                        bytes,
                        usage: usage.also(BufferUse::COPY_DST),
                    },
                ),
                usage,
            )
        };
        let mut reads = vec![
            read("globals", GLOBAL_BYTES as u64, BufferUse::UNIFORM),
            read("instances", object_bytes, BufferUse::STORAGE),
        ];
        for (vertices, indices) in meshes {
            reads.extend([
                read("vertices", vertices, BufferUse::VERTEX),
                read("indices", indices, BufferUse::INDEX),
            ]);
        }
        for _ in 0..materials {
            reads.push(read("material", MATERIAL_BYTES as u64, BufferUse::UNIFORM));
        }
        for &(extent, image_format) in material_images {
            let image = graph.texture(
                if image_format == ColorFormat::Rgba8Srgb {
                    "base color image"
                } else {
                    "metallic-roughness image"
                },
                Origin::Input,
                TextureDesc {
                    extent: Extent::Fixed(extent),
                    format: Format::Color(image_format),
                    samples: 1,
                    usage: TextureUse::SAMPLED.also(TextureUse::COPY_DST),
                },
            );
            reads.push(Access::Texture(image, TextureUse::SAMPLED));
        }
        let mut operation = Pass {
            name: "instanced opaque scene",
            reads,
            writes: vec![
                Write {
                    access: Access::Texture(target, output_write),
                    load: false,
                    store: Store::Keep,
                },
                Write {
                    access: Access::Texture(depths, TextureUse::DEPTH),
                    load: false,
                    store: Store::Discard,
                },
            ],
        };
        if msaa4 {
            let multisampled = graph.texture(
                "scene multisampled color",
                Origin::Transient,
                TextureDesc {
                    extent: Extent::Drawable,
                    format,
                    samples: 4,
                    usage: TextureUse::COLOR,
                },
            );
            operation.writes.push(Write {
                access: Access::Texture(multisampled, TextureUse::COLOR),
                load: false,
                store: Store::Discard,
            });
        }
        graph.export(Access::Texture(target, output));
        Ok((graph, operation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_plan_preserves_light_binding_and_shared_depth_description() {
        for size in [1024, 2048] {
            let (mut graph, mut main) = SceneGraph::declare(
                [(96, 6)].into_iter(),
                1,
                &[([1; 2], ColorFormat::Rgba8Srgb)],
                112,
                ColorFormat::Rgba8Srgb,
                TextureUse::COPY_SRC,
                false,
            )
            .unwrap();
            let writer = SceneGraph::add_shadow(&mut graph, &mut main, size);
            graph.add_pass(main.clone());
            graph.add_pass(writer.clone());
            let plan = SceneGraph::compile(&graph, &main, Some(&writer), [64, 64]).unwrap();
            let read = *main.reads.last().unwrap();
            let write = writer.writes[0].access;
            let expected = Format::Depth(DepthFormat::Depth32Float);
            for (access, pass) in [(write, 0), (read, 1)] {
                let desc = plan.resource_at(access, pass).unwrap();
                assert!(matches!(desc.desc, crate::graph::Desc::Texture(d)
                    if d.dimensions([64, 64]) == [size; 2] && d.format == expected && d.samples == 1));
            }
        }
    }

    #[test]
    fn scene_declares_material_images_with_their_formats_only_in_the_opaque_pass() {
        let (mut graph, mut main) = SceneGraph::declare(
            [(96, 6)].into_iter(),
            2,
            &[
                ([1; 2], ColorFormat::Rgba8Srgb),
                ([4, 8], ColorFormat::Rgba8),
            ],
            112,
            ColorFormat::Rgba8Srgb,
            TextureUse::COPY_SRC,
            false,
        )
        .unwrap();
        let writer = SceneGraph::add_shadow(&mut graph, &mut main, 1024);
        assert!(
            writer
                .reads
                .iter()
                .all(|access| matches!(access, Access::Buffer(..)))
        );
        graph.add_pass(main.clone());
        graph.add_pass(writer.clone());
        let plan = SceneGraph::compile(&graph, &main, Some(&writer), [64; 2]).unwrap();
        let sizes: Vec<_> = main
            .reads
            .iter()
            .filter_map(|&access| {
                let resource = plan.resource_at(access, 1)?;
                let crate::graph::Desc::Texture(desc) = resource.desc else {
                    return None;
                };
                if let Format::Color(format) = desc.format {
                    Some((desc.dimensions([64; 2]), format))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            sizes,
            [
                ([1; 2], ColorFormat::Rgba8Srgb),
                ([4, 8], ColorFormat::Rgba8)
            ]
        );
    }

    #[test]
    fn scene_rejects_an_undeclared_shadow_uniform() {
        let (mut graph, mut main) = SceneGraph::declare(
            [(96, 6)].into_iter(),
            1,
            &[([1; 2], ColorFormat::Rgba8Srgb)],
            112,
            ColorFormat::Rgba8Srgb,
            TextureUse::COPY_SRC,
            false,
        )
        .unwrap();
        let mut writer = SceneGraph::add_shadow(&mut graph, &mut main, 2048);
        writer.reads.pop();
        graph.add_pass(main.clone());
        graph.add_pass(writer.clone());
        assert!(matches!(
            SceneGraph::compile(&graph, &main, Some(&writer), [64, 64]),
            Err(GraphError::InvalidOperation(_))
        ));
    }

    #[test]
    fn scene_rejects_index_in_place_of_vertex_read() {
        let (mut graph, operation) = SceneGraph::declare(
            [(96, 6)].into_iter(),
            1,
            &[([1; 2], ColorFormat::Rgba8Srgb)],
            112,
            ColorFormat::Rgba8Srgb,
            TextureUse::COPY_SRC,
            false,
        )
        .unwrap();
        let mut mismatched = operation.clone();
        mismatched.reads[2] = mismatched.reads[3];
        graph.add_pass(mismatched);
        assert!(matches!(
            SceneGraph::compile(&graph, &operation, None, [64, 64]),
            Err(GraphError::InvalidOperation(_))
        ));
    }
}
