use std::{error::Error, io, sync::Arc};

use mythraan_assets::{
    BaseColorTexture, StaticMaterialModel, StaticMesh, StaticModel, StaticPart, StaticPbrModel,
};
use mythraan_ecs::World;
use mythraan_math::{
    aabb::Aabb,
    camera::Camera,
    glam::{DVec3, Vec3},
    transform::Transform,
};
use mythraan_render::scene::{
    Material, MaterialRef, Mesh, ModelPart, PbrModelPart, SceneResources,
};

use crate::studio_scene::{EDITOR_STUDIO_SRGB, studio_material};

const PREVIEW_SPAN: f64 = 3.0;

pub(super) fn pack_textured_model(model: StaticPbrModel) -> io::Result<(Aabb, Vec<PbrModelPart>)> {
    let fit = PreviewFit::new(model.bounds)?;
    let bounds = Aabb {
        min: fit.position(model.bounds.min),
        max: fit.position(model.bounds.max),
    };
    let parts = model
        .parts
        .into_iter()
        .map(|part| {
            let source = part.base.primitive;
            let mesh = pack_mesh(&source.geometry, &fit).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "node {}, mesh {}, primitive {}: {error}",
                        source.node_index, source.mesh_index, source.primitive_index
                    ),
                )
            })?;
            let [r, g, b, _] = part.base.base_color_factor;
            Ok(PbrModelPart {
                base: ModelPart {
                    mesh,
                    material: Material {
                        base: [r, g, b, 1.0],
                    },
                    base_color_texture: part.base.base_color_texture,
                },
                surface: part.surface,
            })
        })
        .collect::<io::Result<_>>()?;
    Ok((bounds, parts))
}

pub(super) fn pack_for_studio(model: &StaticModel) -> io::Result<Mesh> {
    let fit = PreviewFit::new(model.bounds)?;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for part in &model.parts {
        let base = vertices.len() / 32;
        let mesh = pack_mesh(&part.geometry, &fit)?;
        for bytes in mesh.indices.as_chunks::<2>().0 {
            let index = base + usize::from(u16::from_le_bytes(*bytes));
            let index = u16::try_from(index).map_err(|_| {
                io::Error::other("the combined GLB mesh exceeds the 16-bit index range")
            })?;
            indices.extend(index.to_le_bytes());
        }
        vertices.extend_from_slice(&mesh.vertices);
    }
    Ok(Mesh {
        vertices: vertices.into_boxed_slice(),
        indices: indices.into_boxed_slice(),
        bounds: Aabb {
            min: fit.position(model.bounds.min),
            max: fit.position(model.bounds.max),
        },
    })
}

pub(super) enum PreviewModel {
    Geometry(StaticModel),
    Materials(StaticMaterialModel),
}

impl PreviewModel {
    pub(super) fn setup(&self) -> Result<(World, SceneResources, Camera), Box<dyn Error>> {
        match self {
            Self::Geometry(model) => build(model),
            Self::Materials(model) => build_materials(model),
        }
    }
}

fn build(model: &StaticModel) -> Result<(World, SceneResources, Camera), Box<dyn Error>> {
    let mut preview = PreviewScene::new(model.bounds)?;
    let neutral = preview
        .resources
        .insert_material(studio_material(EDITOR_STUDIO_SRGB));
    for part in &model.parts {
        preview.add(part, neutral.clone(), "GLB")?;
    }
    preview.finish()
}

fn build_materials(
    model: &StaticMaterialModel,
) -> Result<(World, SceneResources, Camera), Box<dyn Error>> {
    let mut preview = PreviewScene::new(model.bounds)?;
    for part in &model.parts {
        // The material importer accepts only opaque materials.
        let [r, g, b, _] = part.base_color_factor;
        let color = Material {
            base: [r, g, b, 1.0],
        };
        let material = if let Some(texture) = &part.base_color_texture {
            preview.resources.insert_textured_material(
                color,
                BaseColorTexture {
                    pixels: Arc::clone(&texture.pixels),
                    sampler: texture.sampler,
                },
            )
        } else {
            preview.resources.insert_material(color)
        };
        preview.add(&part.primitive, material, "glTF")?;
    }
    preview.finish()
}

struct PreviewScene {
    fit: PreviewFit,
    world: World,
    resources: SceneResources,
}

impl PreviewScene {
    fn new(bounds: Aabb) -> io::Result<Self> {
        Ok(Self {
            fit: PreviewFit::new(bounds)?,
            world: World::new(),
            resources: SceneResources::default(),
        })
    }

    fn add(
        &mut self,
        part: &StaticPart,
        material: MaterialRef,
        format: &str,
    ) -> Result<(), Box<dyn Error>> {
        let mesh = pack_mesh(&part.geometry, &self.fit).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "{format} node {}, mesh {}, primitive {}: {error}",
                    part.node_index, part.mesh_index, part.primitive_index
                ),
            )
        })?;
        let entity = self.world.spawn()?;
        self.world
            .insert(entity, self.resources.insert_mesh(mesh))?;
        self.world.insert(entity, material)?;
        self.world.insert(entity, Transform::IDENTITY)?;
        Ok(())
    }

    fn finish(mut self) -> Result<(World, SceneResources, Camera), Box<dyn Error>> {
        self.world.propagate_transforms()?;
        let camera = Camera::looking_at(Vec3::new(4.6, 3.3, 6.4), Vec3::new(0.0, 0.8, 0.0), 3.0)
            .ok_or_else(|| io::Error::other("invalid model preview camera"))?;
        Ok((self.world, self.resources, camera))
    }
}

struct PreviewFit {
    origin: DVec3,
    scale: f64,
}

impl PreviewFit {
    fn new(bounds: Aabb) -> io::Result<Self> {
        let min = bounds.min.as_dvec3();
        let max = bounds.max.as_dvec3();
        let span = (max - min).max_element();
        if !span.is_finite() || span <= 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "GLB has no measurable extent",
            ));
        }
        Ok(Self {
            origin: ((min + max) * 0.5).with_y(min.y),
            scale: PREVIEW_SPAN / span,
        })
    }

    fn position(&self, position: Vec3) -> Vec3 {
        ((position.as_dvec3() - self.origin) * self.scale).as_vec3()
    }
}

fn pack_mesh(mesh: &StaticMesh, fit: &PreviewFit) -> io::Result<Mesh> {
    let mut indices = Vec::with_capacity(mesh.indices.len() * size_of::<u16>());
    for &index in &mesh.indices {
        let word = u16::try_from(index).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("index {index} exceeds the preview's 16-bit index range"),
            )
        })?;
        indices.extend(word.to_le_bytes());
    }
    let mut vertices = Vec::with_capacity(mesh.vertices.len() * 8 * size_of::<f32>());
    for vertex in &mesh.vertices {
        let position = fit.position(Vec3::from_array(vertex.position)).to_array();
        for value in position.into_iter().chain(vertex.normal).chain(vertex.uv) {
            vertices.extend(value.to_le_bytes());
        }
    }
    Ok(Mesh {
        vertices: vertices.into_boxed_slice(),
        indices: indices.into_boxed_slice(),
        bounds: Aabb {
            min: fit.position(mesh.bounds.min),
            max: fit.position(mesh.bounds.max),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_assets::StaticVertex;
    use mythraan_render::scene::MeshRef;

    const FIXTURE: &[u8] = include_bytes!("../../../mythraan_assets/tests/data/asymmetric.glb");
    const CANTILEVER: &[u8] = include_bytes!("../../examples/walkthrough/data/cantilever.glb");

    const SIGNAL_PANEL: &str = "signal-panel/panel.gltf";

    fn signal_panel_mount() -> mythraan_core::vfs::DirVfs {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/walkthrough/data");
        mythraan_core::vfs::DirVfs::new(root).unwrap()
    }

    #[test]
    fn loads_the_signal_panel_fixture_with_two_distinct_materials() {
        let input = super::super::PreviewPath::Gltf(SIGNAL_PANEL);
        let mode = super::super::load_preview(&signal_panel_mount(), input).unwrap();
        let super::super::scene::Mode::ModelPreview(PreviewModel::Materials(model)) = mode else {
            panic!("glTF preview did not load material data");
        };
        assert_eq!(model.parts.len(), 2);
        let body = &model.parts[0];
        assert_eq!(body.base_color_factor, [0.15, 0.21, 0.26, 1.0]);
        assert!(body.base_color_texture.is_none());

        let plate = &model.parts[1];
        assert_eq!(plate.base_color_factor, [0.92, 0.96, 1.0, 1.0]);
        let image = plate.base_color_texture.as_ref().unwrap();
        assert_eq!(image.pixels.extent(), [96, 48]);
        assert_eq!(image.pixels.role(), mythraan_assets::TextureRole::Srgb);
        let offset = (13 * 96 + 10) * 4;
        assert_eq!(
            image.pixels.rgba8()[offset..offset + 4],
            [236, 144, 41, 255]
        );
        assert_eq!(plate.primitive.geometry.vertices[0].uv, [0.0, 0.0]);
        assert_eq!(plate.primitive.geometry.vertices[2].uv, [1.0, 1.0]);
    }

    #[test]
    fn maps_opaque_gltf_color_and_shares_decoded_pixels_with_the_scene() {
        let geometry = mythraan_assets::decode_static_model_glb(FIXTURE).unwrap();
        let pixels = Arc::new(
            mythraan_assets::decode_texture(
                include_bytes!("../../examples/walkthrough/data/signal-panel/plate.png"),
                mythraan_assets::TextureRole::Srgb,
            )
            .unwrap(),
        );
        let model = StaticMaterialModel {
            bounds: geometry.bounds,
            parts: vec![mythraan_assets::StaticMaterialPart {
                primitive: geometry.parts.into_iter().next().unwrap(),
                base_color_factor: [0.25, 0.5, 0.75, 0.125],
                base_color_texture: Some(BaseColorTexture {
                    pixels: Arc::clone(&pixels),
                    sampler: mythraan_assets::TextureSampler::default(),
                }),
            }],
        };
        let owners = Arc::strong_count(&pixels);
        let (world, resources, _) = PreviewModel::Materials(model).setup().unwrap();
        let mut materials = world.query::<&MaterialRef>();
        let (_, material) = materials.next().unwrap();
        assert!(materials.next().is_none());
        assert_eq!(
            resources.material(material).unwrap().base,
            [0.25, 0.5, 0.75, 1.0]
        );
        // The temporary source model is dropped after setup, leaving the original
        // probe and the scene catalog as the two owners of the decoded pixels.
        assert_eq!(Arc::strong_count(&pixels), owners);
        drop(resources);
        assert_eq!(Arc::strong_count(&pixels), owners - 1);
    }

    #[test]
    fn packs_renderer_vertices_and_preserves_triangle_winding() {
        let model = mythraan_assets::decode_static_model_glb(FIXTURE).unwrap();
        let (world, resources, _) = build(&model).unwrap();
        let mut objects = world.query::<(&MeshRef, &MaterialRef)>();
        let (_, (mesh, material)) = objects.next().unwrap();
        assert!(objects.next().is_none());
        assert!(resources.material(material).is_some());
        let mesh = resources.mesh(mesh).unwrap();
        assert_eq!(mesh.indices.as_ref(), [0, 0, 1, 0, 2, 0]);
        assert_eq!(mesh.vertices.len(), 3 * 32);
        let first: Vec<_> = mesh.vertices[..32]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect();
        assert_eq!(
            first,
            [-1.5, 0.0, -0.75, 0.0, 0.894_427_2, -0.447_213_6, 0.0, 0.0]
        );
        assert_eq!(mesh.bounds.min, Vec3::new(-1.5, 0.0, -0.75));
        assert_eq!(mesh.bounds.max, Vec3::new(1.5, 0.75, 0.75));
    }

    #[test]
    fn checks_index_width_before_encoding() {
        let bounds = Aabb {
            min: Vec3::ZERO,
            max: Vec3::ONE,
        };
        let mut mesh = StaticMesh {
            vertices: vec![StaticVertex {
                position: [0.0; 3],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0; 2],
            }],
            indices: vec![0, u16::MAX.into(), 0],
            bounds,
        };
        let fit = PreviewFit::new(bounds).unwrap();
        assert_eq!(
            pack_mesh(&mesh, &fit).unwrap().indices.as_ref(),
            [0, 0, 255, 255, 0, 0]
        );
        mesh.indices[1] = u32::from(u16::MAX) + 1;
        let Err(error) = pack_mesh(&mesh, &fit) else {
            panic!("index outside u16 unexpectedly accepted");
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("65536"));
    }

    #[test]
    fn frames_extreme_positions_before_converting_to_f32() {
        for magnitude in [f32::MAX, f32::from_bits(1)] {
            let min = Vec3::new(-magnitude, -magnitude, -magnitude);
            let max = Vec3::splat(magnitude);
            let fit = PreviewFit::new(Aabb { min, max }).unwrap();
            assert_eq!(fit.position(min), Vec3::new(-1.5, 0.0, -1.5));
            assert_eq!(fit.position(max), Vec3::new(1.5, 3.0, 1.5));
        }
    }

    #[test]
    fn builds_every_part_of_the_cantilever_preview_with_outward_normals() {
        let model = mythraan_assets::decode_static_model_glb(CANTILEVER).unwrap();
        let source: Vec<_> = model
            .parts
            .iter()
            .map(|part| (part.node_index, part.mesh_index, part.primitive_index))
            .collect();
        assert_eq!(
            source,
            [(0, 0, 0), (0, 0, 1), (1, 1, 0), (1, 1, 1), (2, 2, 0)]
        );
        let (world, resources, _) = build(&model).unwrap();
        let mesh_count = world
            .query::<&MeshRef>()
            .inspect(|(_, mesh)| {
                let mesh = resources.mesh(mesh).unwrap();
                assert_eq!(mesh.indices.len(), 36 * size_of::<u16>());
                assert_eq!(mesh.vertices.len(), 24 * 32);
            })
            .count();
        assert_eq!(mesh_count, source.len());
        for part in &model.parts {
            let mesh = &part.geometry;
            for triangle in mesh.indices.chunks_exact(3) {
                let vertex = |corner: usize| mesh.vertices[triangle[corner] as usize];
                let [a, b, c] =
                    std::array::from_fn(|corner| Vec3::from_array(vertex(corner).position));
                let normal = (b - a).cross(c - a).normalize();
                assert!(normal.dot(Vec3::from_array(vertex(0).normal)) > 0.999_9);
            }
        }
    }
}
