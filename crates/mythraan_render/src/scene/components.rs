use mythraan_assets::{BaseColorTexture, MetallicRoughness};
use mythraan_core::{arena::Arena, handle::Handle};
use mythraan_math::aabb::Aabb;

/// ECS reference to a renderer-owned mesh.
#[derive(Clone, Debug)]
pub struct MeshRef(Handle<Mesh>);

/// ECS reference to a renderer-owned material.
#[derive(Clone, Debug)]
pub struct MaterialRef(Handle<SceneMaterial>);

/// Geometry and local bounds for an indexed mesh.
pub struct Mesh {
    /// Interleaved position, normal, and UV as little-endian floats.
    pub vertices: Box<[u8]>,
    /// Little-endian 16-bit triangle indices.
    pub indices: Box<[u8]>,
    /// Conservative bounds enclosing the mesh in local space.
    pub bounds: Aabb,
}

/// Data for an opaque scene material.
pub struct Material {
    /// Linear RGBA base color.
    pub base: [f32; 4],
}

pub(super) struct SceneMaterial {
    pub(super) color: Material,
    pub(super) texture: Option<BaseColorTexture>,
    pub(super) surface: Option<MetallicRoughness>,
}

/// Mesh and material registry used by ECS scene extraction.
#[derive(Default)]
pub struct SceneResources {
    meshes: Arena<Mesh>,
    materials: Arena<SceneMaterial>,
}

impl Mesh {
    /// Returns the unit cube geometry shared with the single-object renderer.
    #[must_use]
    pub fn unit_cube() -> Self {
        Self {
            vertices: Box::new(crate::cube_mesh::vertex_bytes()),
            indices: Box::new(crate::cube_mesh::index_bytes(false)),
            bounds: Aabb {
                min: mythraan_math::glam::Vec3::splat(-0.5),
                max: mythraan_math::glam::Vec3::splat(0.5),
            },
        }
    }
}

impl SceneResources {
    pub(super) fn meshes(&self) -> impl Iterator<Item = (usize, &Mesh)> {
        self.meshes
            .iter_borrowed()
            .map(|(handle, mesh)| (handle.index(), mesh))
    }

    pub(super) fn materials(&self) -> impl Iterator<Item = (usize, &SceneMaterial)> {
        self.materials
            .iter_borrowed()
            .map(|(handle, material)| (handle.index(), material))
    }

    /// Registers a mesh and returns the component that refers to it.
    #[must_use]
    pub fn insert_mesh(&mut self, mesh: Mesh) -> MeshRef {
        MeshRef(self.meshes.insert(mesh))
    }

    /// Registers a material and returns the component that refers to it.
    #[must_use]
    pub fn insert_material(&mut self, material: Material) -> MaterialRef {
        MaterialRef(self.materials.insert(SceneMaterial {
            color: material,
            texture: None,
            surface: None,
        }))
    }

    /// Registers an opaque base color factor and a shared sRGB texture.
    ///
    /// Scene creation uploads the texture, validates its sRGB role, and binds its
    /// sampler. The texture affects RGB. Alpha comes from the material factor.
    #[must_use]
    pub fn insert_textured_material(
        &mut self,
        material: Material,
        texture: BaseColorTexture,
    ) -> MaterialRef {
        MaterialRef(self.materials.insert(SceneMaterial {
            color: material,
            texture: Some(texture),
            surface: None,
        }))
    }

    pub(super) fn insert_model_material(&mut self, material: SceneMaterial) -> MaterialRef {
        MaterialRef(self.materials.insert(material))
    }

    /// Unregisters a mesh from this CPU catalog.
    pub fn remove_mesh(&mut self, reference: &MeshRef) -> Option<Mesh> {
        self.meshes.remove(&reference.0)
    }

    /// Unregisters a material from this CPU catalog.
    pub fn remove_material(&mut self, reference: &MaterialRef) -> Option<Material> {
        self.materials.remove(&reference.0).map(|entry| entry.color)
    }

    /// Resolves a live mesh reference from this registry.
    #[must_use]
    pub fn mesh(&self, reference: &MeshRef) -> Option<&Mesh> {
        self.meshes.get(&reference.0)
    }

    pub(super) fn mesh_mut(&mut self, reference: &MeshRef) -> Option<&mut Mesh> {
        self.meshes.get_mut(&reference.0)
    }

    /// Resolves a live material reference from this registry.
    #[must_use]
    pub fn material(&self, reference: &MaterialRef) -> Option<&Material> {
        self.materials.get(&reference.0).map(|entry| &entry.color)
    }
}

impl MeshRef {
    pub(super) fn slot(&self) -> usize {
        self.0.index()
    }
}

impl MaterialRef {
    pub(super) fn slot(&self) -> usize {
        self.0.index()
    }
}
