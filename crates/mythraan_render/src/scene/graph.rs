use mythraan_gpu::{
    ColorFormat, DepthFormat, DepthTextureHandle, Gpu, GpuError, ResourceScope, ScopedResource,
    TextureHandle,
};

use crate::graph::{
    Access, BufferDesc, BufferUse, Extent, Format, Graph, GraphError, Origin, Pass, Plan, Store,
    TextureDesc, TextureUse, Write,
};

use super::gpu_data::{GLOBAL_BYTES, GpuMesh, MATERIAL_BYTES, MaterialImage, SceneGpu};
use super::{
    hdr::{self, HdrTarget},
    ibl::{
        SH_BYTES,
        bake::{CUBE_EDGE, LUT_EDGE},
    },
    shadow_resources::ShadowResources,
};

pub(super) const SHADOW_PASSES: [&str; 2] = ["directional shadow", "far directional shadow"];

pub(super) struct SceneGraph {
    pub(super) size: [u32; 2],
    pub(super) output: TextureUse,
    pub(super) depth: DepthTextureHandle,
    pub(super) multisampled_color: Option<TextureHandle>,
    pub(super) plan: Plan,
    pub(super) hdr: Option<HdrTarget>,
    _ownership: ResourceScope,
}

pub(super) struct GraphCatalog<'a> {
    pub(super) active: &'a SceneGpu,
    pub(super) mesh_edit: Option<(usize, Option<&'a GpuMesh>)>,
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
                mesh_edit: None,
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
            .enumerate()
            .filter_map(|(index, mesh)| match catalog.mesh_edit {
                Some((slot, replacement)) if index == slot => replacement,
                _ => mesh.as_ref(),
            })
            .chain(catalog.meshes)
            .map(|mesh| (mesh.vertex_bytes, u64::from(mesh.index_count) * 2));
        let materials = catalog.active.materials.iter().flatten().count() + catalog.meshes.len();
        let material_images = catalog.active.material_images.iter().chain(catalog.images);
        let invalid = |_| GpuError::InvalidDescriptor("invalid instance graph");
        let msaa4 = shadow.is_some_and(ShadowResources::msaa4);
        let (mut graph, mut operation, tone) = Self::declare_for_display(
            meshes,
            materials,
            material_images,
            object_bytes,
            color,
            output,
            (msaa4, catalog.active.hdr_display),
        )
        .map_err(invalid)?;
        if shadow.is_some() && catalog.active.environment.is_some() {
            Self::add_environment(&mut graph, &mut operation);
        }
        let writers = [
            shadow.map(|s| {
                Self::add_shadow(&mut graph, &mut operation, s.resolution, SHADOW_PASSES[0])
            }),
            shadow.and_then(|s| s.far.as_ref()).map(|s| {
                Self::add_shadow(&mut graph, &mut operation, s.resolution, SHADOW_PASSES[1])
            }),
        ];
        graph.add_pass(operation.clone());
        for pass in writers.iter().flatten() {
            graph.add_pass(pass.clone());
        }
        if let Some(tone) = &tone {
            graph.add_pass(tone.clone());
            Self::validate_tone_source(&operation, tone).map_err(invalid)?;
        }
        let plan = Self::compile_ordered(
            &graph,
            &operation,
            writers.each_ref().map(Option::as_ref),
            tone.as_ref(),
            size,
        )
        .map_err(invalid)?;
        let hdr = match catalog.active.hdr_display {
            Some(display) => Some(HdrTarget::new(gpu, size, display).await?),
            None => None,
        };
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
            hdr,
            _ownership: ownership,
        })
    }

    fn add_environment(graph: &mut Graph, main: &mut Pass) {
        let coefficients = graph.buffer(
            "diffuse environment",
            Origin::Input,
            BufferDesc {
                bytes: SH_BYTES as u64,
                usage: BufferUse::UNIFORM,
            },
        );
        main.reads
            .push(Access::Buffer(coefficients, BufferUse::UNIFORM));
        // The graph records each external texture as a whole resource.
        for (name, edge) in [
            ("specular environment", CUBE_EDGE),
            ("environment BRDF", LUT_EDGE),
        ] {
            let image = graph.texture(
                name,
                Origin::Input,
                TextureDesc {
                    extent: Extent::Fixed([edge as u32; 2]),
                    format: Format::Color(ColorFormat::Rgba8),
                    samples: 1,
                    usage: TextureUse::SAMPLED,
                },
            );
            main.reads.push(Access::Texture(image, TextureUse::SAMPLED));
        }
    }

    fn add_shadow(graph: &mut Graph, main: &mut Pass, resolution: u32, name: &'static str) -> Pass {
        let map = graph.texture(
            name,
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
            name,
            reads,
            writes: vec![Write {
                access: Access::Texture(map, TextureUse::DEPTH),
                load: false,
                store: Store::Keep,
            }],
        }
    }

    #[cfg(test)]
    fn compile(
        graph: &Graph,
        operation: &Pass,
        writer: Option<&Pass>,
        size: [u32; 2],
    ) -> Result<Plan, GraphError> {
        Self::compile_ordered(graph, operation, [writer, None], None, size)
    }

    fn compile_ordered(
        graph: &Graph,
        operation: &Pass,
        writers: [Option<&Pass>; 2],
        tone: Option<&Pass>,
        size: [u32; 2],
    ) -> Result<Plan, GraphError> {
        let plan = graph.compile(size)?;
        let bindings = writers.into_iter().flatten().count() * 2;
        let start = operation
            .reads
            .len()
            .checked_sub(bindings)
            .ok_or(GraphError::InvalidOperation(operation.name))?;
        for (writer, bindings) in writers
            .into_iter()
            .flatten()
            .zip(operation.reads[start..].as_chunks::<2>().0)
        {
            Self::validate_shadow_accesses(operation, writer, bindings)?;
        }
        plan.validate_operations(
            writers
                .into_iter()
                .flatten()
                .chain(std::iter::once(operation))
                .chain(tone),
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

    fn validate_shadow_accesses(
        main: &Pass,
        writer: &Pass,
        bindings: &[Access],
    ) -> Result<(), GraphError> {
        let mismatch = || GraphError::InvalidOperation(writer.name);
        let [
            light @ Access::Buffer(_, BufferUse::UNIFORM),
            Access::Texture(map, TextureUse::SAMPLED),
        ] = bindings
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

    fn validate_tone_source(main: &Pass, tone: &Pass) -> Result<(), GraphError> {
        match main.writes.first().map(|write| write.access) {
            Some(Access::Texture(color, TextureUse::COLOR))
                if tone.reads == [Access::Texture(color, TextureUse::SAMPLED)] =>
            {
                Ok(())
            }
            _ => Err(GraphError::InvalidOperation(hdr::PASS)),
        }
    }

    #[cfg(test)]
    fn declare<'a>(
        meshes: impl Iterator<Item = (u64, u64)>,
        materials: usize,
        material_images: impl IntoIterator<Item = &'a MaterialImage>,
        object_bytes: u64,
        color: ColorFormat,
        output: TextureUse,
        msaa4: bool,
    ) -> Result<(Graph, Pass), GraphError> {
        let (graph, main, _) = Self::declare_for_display(
            meshes,
            materials,
            material_images,
            object_bytes,
            color,
            output,
            (msaa4, None),
        )?;
        Ok((graph, main))
    }

    fn declare_for_display<'a>(
        meshes: impl Iterator<Item = (u64, u64)>,
        materials: usize,
        material_images: impl IntoIterator<Item = &'a MaterialImage>,
        object_bytes: u64,
        color: ColorFormat,
        output: TextureUse,
        (msaa4, display): (bool, Option<ColorFormat>),
    ) -> Result<(Graph, Pass, Option<Pass>), GraphError> {
        if display.is_some() && (msaa4 || color != ColorFormat::Rgba16Float) {
            return Err(GraphError::InvalidOperation(hdr::PASS));
        }
        let mut graph = Graph::new()?;
        let output_write = if msaa4 {
            TextureUse::RESOLVE
        } else {
            TextureUse::COLOR
        };
        let format = Format::Color(color);
        let target = graph.texture(
            "scene output",
            if display.is_some() {
                Origin::Transient
            } else {
                Origin::Output
            },
            TextureDesc {
                extent: Extent::Drawable,
                format,
                samples: 1,
                usage: output_write.also(if display.is_some() {
                    TextureUse::SAMPLED
                } else {
                    output
                }),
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
        let tone = display.map(|display| {
            let mapped = graph.texture(
                "display output",
                Origin::Output,
                TextureDesc {
                    extent: Extent::Drawable,
                    format: Format::Color(display),
                    samples: 1,
                    usage: TextureUse::COLOR.also(output),
                },
            );
            graph.export(Access::Texture(mapped, output));
            Pass {
                name: hdr::PASS,
                reads: vec![Access::Texture(target, TextureUse::SAMPLED)],
                writes: vec![Write {
                    access: Access::Texture(mapped, TextureUse::COLOR),
                    load: false,
                    store: Store::Keep,
                }],
            }
        });
        if tone.is_none() {
            graph.export(Access::Texture(target, output));
        }
        Ok((graph, operation, tone))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_graph_orders_shadow_scene_and_tone_mapping_with_one_source() {
        let (mut graph, mut scene, tone) = SceneGraph::declare_for_display(
            [(96, 6)].into_iter(),
            1,
            &[],
            112,
            ColorFormat::Rgba16Float,
            TextureUse::PRESENT,
            (false, Some(ColorFormat::Bgra8Srgb)),
        )
        .unwrap();
        let mut tone = tone.unwrap();
        let writer = SceneGraph::add_shadow(&mut graph, &mut scene, 1024, SHADOW_PASSES[0]);
        graph.add_pass(tone.clone());
        graph.add_pass(scene.clone());
        graph.add_pass(writer.clone());
        assert!(SceneGraph::validate_tone_source(&scene, &tone).is_ok());
        let plan = SceneGraph::compile_ordered(
            &graph,
            &scene,
            [Some(&writer), None],
            Some(&tone),
            [32; 2],
        )
        .unwrap();
        let source = plan.resource_at(tone.reads[0], 2).unwrap();
        assert!(matches!(source.desc, crate::graph::Desc::Texture(desc)
            if desc.format == Format::Color(ColorFormat::Rgba16Float) && desc.samples == 1));
        tone.reads[0] = tone.writes[0].access;
        assert!(SceneGraph::validate_tone_source(&scene, &tone).is_err());
    }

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
            let writer = SceneGraph::add_shadow(&mut graph, &mut main, size, SHADOW_PASSES[0]);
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
    fn cascade_graph_requires_both_exact_depth_writers_before_main() {
        let (mut graph, mut main) = SceneGraph::declare(
            [(96, 6)].into_iter(),
            1,
            &[],
            336,
            ColorFormat::Rgba8Srgb,
            TextureUse::COPY_SRC,
            false,
        )
        .unwrap();
        let near = SceneGraph::add_shadow(&mut graph, &mut main, 1024, SHADOW_PASSES[0]);
        let far = SceneGraph::add_shadow(&mut graph, &mut main, 2048, SHADOW_PASSES[1]);
        graph.add_pass(main.clone());
        graph.add_pass(near.clone());
        graph.add_pass(far.clone());
        let writers = [Some(&near), Some(&far)];
        let compile =
            |pass: &Pass| SceneGraph::compile_ordered(&graph, pass, writers, None, [64; 2]);
        let plan = compile(&main).unwrap();
        assert_ne!(near.writes[0].access, far.writes[0].access);
        for (i, (writer, size)) in [(&near, 1024), (&far, 2048)].into_iter().enumerate() {
            let source = plan.resource_at(writer.writes[0].access, i).unwrap();
            assert!(matches!(source.desc, crate::graph::Desc::Texture(d)
                if d.dimensions([64; 2]) == [size; 2] && d.samples == 1 && d.format == Format::Depth(DepthFormat::Depth32Float)));
        }
        let end = main.reads.len();
        main.reads.swap(end - 1, end - 3);
        assert!(SceneGraph::compile_ordered(&graph, &main, writers, None, [64; 2]).is_err());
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
        let writer = SceneGraph::add_shadow(&mut graph, &mut main, 1024, SHADOW_PASSES[0]);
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
        let mut writer = SceneGraph::add_shadow(&mut graph, &mut main, 2048, SHADOW_PASSES[0]);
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
