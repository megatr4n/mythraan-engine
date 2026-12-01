use mythraan_gpu::{
    ColorFormat, DepthFormat, DepthTextureHandle, Gpu, GpuError, ResourceScope, ScopedResource,
};

use crate::graph::{
    Access, BufferDesc, BufferUse, Extent, Format, Graph, GraphError, Origin, Pass, Plan, Store,
    TextureDesc, TextureUse, Write,
};

use super::gpu_data::{GLOBAL_BYTES, SceneGpu};

pub(super) struct SceneGraph {
    pub(super) size: [u32; 2],
    pub(super) output: TextureUse,
    pub(super) depth: DepthTextureHandle,
    pub(super) plan: Plan,
    _ownership: ResourceScope,
}

impl SceneGraph {
    pub(super) fn new(
        gpu: &mut Gpu,
        catalog: &SceneGpu,
        object_bytes: u64,
        size: [u32; 2],
        color: ColorFormat,
        output: TextureUse,
    ) -> Result<Self, GpuError> {
        let meshes = catalog
            .meshes
            .iter()
            .flatten()
            .map(|mesh| (mesh.vertex_bytes, u64::from(mesh.index_count) * 2));
        let materials = catalog.materials.iter().flatten().count();
        let invalid = |_| GpuError::InvalidDescriptor("invalid instance graph");
        let (mut graph, operation) =
            Self::declare(meshes, materials, object_bytes, color, output).map_err(invalid)?;
        graph.add_pass(operation.clone());
        let plan = Self::compile(&graph, &operation, size).map_err(invalid)?;
        let mut ownership = gpu.resource_scope()?;
        let depth = gpu.create_depth_texture(size, DepthFormat::Depth32Float)?;
        ownership.track(ScopedResource::DepthTexture(depth.clone()));
        Ok(Self {
            size,
            output,
            depth,
            plan,
            _ownership: ownership,
        })
    }

    fn compile(graph: &Graph, operation: &Pass, size: [u32; 2]) -> Result<Plan, GraphError> {
        let plan = graph.compile(size)?;
        let mismatch = || GraphError::InvalidOperation(operation.name);
        plan.encode_into(&mut [()], mismatch(), |pass| {
            // Draws select a subset of this catalog and always bind the
            // shared uniforms, instance table and attachments as declared.
            (pass == operation).then_some(()).ok_or_else(mismatch)
        })?;
        Ok(plan)
    }

    fn declare(
        meshes: impl Iterator<Item = (u64, u64)>,
        materials: usize,
        object_bytes: u64,
        color: ColorFormat,
        output: TextureUse,
    ) -> Result<(Graph, Pass), GraphError> {
        let mut graph = Graph::new()?;
        let target = graph.texture(
            "scene output",
            Origin::Output,
            TextureDesc {
                extent: Extent::Drawable,
                format: Format::Color(color),
                samples: 1,
                usage: TextureUse::COLOR.also(output),
            },
        );
        let depths = graph.texture(
            "scene depth",
            Origin::Transient,
            TextureDesc {
                extent: Extent::Drawable,
                format: Format::Depth(DepthFormat::Depth32Float),
                samples: 1,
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
            reads.push(read("material", 16, BufferUse::UNIFORM));
        }
        let operation = Pass {
            name: "instanced opaque scene",
            reads,
            writes: vec![
                Write {
                    access: Access::Texture(target, TextureUse::COLOR),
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
        graph.export(Access::Texture(target, output));
        Ok((graph, operation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_rejects_index_in_place_of_vertex_read() {
        let (mut graph, operation) = SceneGraph::declare(
            [(96, 6)].into_iter(),
            1,
            112,
            ColorFormat::Rgba8Srgb,
            TextureUse::COPY_SRC,
        )
        .unwrap();
        let mut mismatched = operation.clone();
        mismatched.reads[2] = mismatched.reads[3];
        graph.add_pass(mismatched);
        assert!(matches!(
            SceneGraph::compile(&graph, &operation, [64, 64]),
            Err(GraphError::InvalidOperation(_))
        ));
    }
}
