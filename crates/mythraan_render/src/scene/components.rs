use mythraan_core::{arena::Arena, handle::Handle};
use mythraan_math::aabb::Aabb;

/// ECS reference to a renderer-owned mesh.
#[derive(Clone, Debug)]
pub struct MeshRef(Handle<Mesh>);

/// ECS reference to a renderer-owned material.
#[derive(Clone, Debug)]
pub struct MaterialRef(Handle<Material>);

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

/// Mesh and material registry used by ECS scene extraction.
#[derive(Default)]
pub struct SceneResources {
    meshes: Arena<Mesh>,
    materials: Arena<Material>,
}

impl SceneResources {
    /// Registers a mesh and returns the component that refers to it.
    #[must_use]
    pub fn insert_mesh(&mut self, mesh: Mesh) -> MeshRef {
        MeshRef(self.meshes.insert(mesh))
    }

    /// Registers a material and returns the component that refers to it.
    #[must_use]
    pub fn insert_material(&mut self, material: Material) -> MaterialRef {
        MaterialRef(self.materials.insert(material))
    }

    /// Unregisters a mesh from this CPU catalog.
    pub fn remove_mesh(&mut self, reference: &MeshRef) -> Option<Mesh> {
        self.meshes.remove(&reference.0)
    }

    /// Unregisters a material from this CPU catalog.
    pub fn remove_material(&mut self, reference: &MaterialRef) -> Option<Material> {
        self.materials.remove(&reference.0)
    }

    /// Resolves a live mesh reference from this registry.
    #[must_use]
    pub fn mesh(&self, reference: &MeshRef) -> Option<&Mesh> {
        self.meshes.get(&reference.0)
    }

    /// Resolves a live material reference from this registry.
    #[must_use]
    pub fn material(&self, reference: &MaterialRef) -> Option<&Material> {
        self.materials.get(&reference.0)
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
