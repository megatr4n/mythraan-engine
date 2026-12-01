use mythraan_gpu::{
    ColorFormat, DepthFormat, DepthTextureHandle, Gpu, GpuError, ResourceScope, ScopedResource,
};

use crate::graph::{
    Access, BufferDesc, BufferUse, Extent, Format, Graph, Origin, Pass, Plan, Store, TextureDesc,
    TextureUse, Write,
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
        let invalid = |_| GpuError::InvalidDescriptor("invalid instance graph");
        let mut graph = Graph::new().map_err(invalid)?;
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
        for mesh in catalog.meshes.iter().flatten() {
            reads.extend([
                read("vertices", mesh.vertex_bytes, BufferUse::VERTEX),
                read("indices", u64::from(mesh.index_count) * 2, BufferUse::INDEX),
            ]);
        }
        for _ in catalog.materials.iter().flatten() {
            reads.push(read("material", 16, BufferUse::UNIFORM));
        }
        graph.add_pass(Pass {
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
        });
        graph.export(Access::Texture(target, output));
        let plan = graph.compile(size).map_err(invalid)?;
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
}
