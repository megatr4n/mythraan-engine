use gltf::json;
use mythraan_math::aabb::Aabb;

use super::{GlbError, MeshBudget, NodeTransform, StaticMesh, decode_primitive, parse_glb};

/// Baked static geometry from one glTF scene.
#[derive(Debug, PartialEq)]
pub struct StaticModel {
    /// Triangle primitives in source order.
    pub parts: Vec<StaticPart>,
    /// Bounds around all the baked parts.
    pub bounds: Aabb,
}

/// A baked primitive and its source indices in the glTF document.
#[derive(Debug, PartialEq)]
pub struct StaticPart {
    /// Index in the source `nodes` array.
    pub node_index: usize,
    /// Index in the source `meshes` array.
    pub mesh_index: usize,
    /// Index within the source mesh's `primitives` array.
    pub primitive_index: usize,
    /// Geometry with the node transform applied.
    pub geometry: StaticMesh,
}

/// Decodes the static indexed triangle primitives of a self-contained GLB 2.0
/// scene. Each primitive produces one baked part in the model.
///
/// # Errors
/// Returns an error for malformed or unsupported data, a scene with no triangle
/// primitives, or data above 16 MiB of source or 64 MiB of decoded geometry.
pub fn decode_static_model_glb(bytes: &[u8]) -> Result<StaticModel, GlbError> {
    let (document, data) = parse_glb(bytes, check_shape)?;
    let node = document
        .nodes()
        .next()
        .ok_or(GlbError::Unsupported("missing mesh node"))?;
    if node.children().len() != 0 || node.skin().is_some() {
        return Err(GlbError::Unsupported("expected a flat, unskinned node"));
    }
    let transform = NodeTransform::prepare(node.transform())?;
    let mesh = node
        .mesh()
        .ok_or(GlbError::Unsupported("node has no mesh"))?;
    let mut budget = MeshBudget::default();
    let mut parts = Vec::new();
    for primitive in mesh.primitives() {
        let primitive_index = primitive.index();
        let geometry = decode_primitive(primitive, data, &transform, &mut budget)?;
        parts.push(StaticPart {
            node_index: node.index(),
            mesh_index: mesh.index(),
            primitive_index,
            geometry,
        });
    }
    let bounds = parts
        .iter()
        .map(|part| part.geometry.bounds)
        .reduce(Aabb::merge)
        .ok_or(GlbError::Unsupported("scene has no triangle primitives"))?;
    Ok(StaticModel { parts, bounds })
}

fn check_shape(root: &json::Root) -> Result<(), GlbError> {
    if !matches!(root.scenes.as_slice(), [scene] if scene.nodes.len() == 1) || root.nodes.len() != 1
    {
        return Err(GlbError::Unsupported(
            "expected one scene with one root node",
        ));
    }
    Ok(())
}
