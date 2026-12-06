use gltf::{Document, Node, Scene};
use mythraan_math::aabb::Aabb;

use super::{GlbError, MeshBudget, NodeTransform, StaticMesh, decode_primitive, parse_glb};

/// Baked static geometry from one glTF scene.
#[derive(Debug, PartialEq)]
pub struct StaticModel {
    /// Parts in scene root order, then source primitive order within each node.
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
/// scene. Uses the default scene, or the sole scene if no default is declared.
/// Each node instance of a primitive produces one baked part.
///
/// # Errors
/// Returns an error for malformed or unsupported data, a scene with no triangle
/// primitives, or data above 16 MiB of source or 64 MiB of decoded geometry.
pub fn decode_static_model_glb(bytes: &[u8]) -> Result<StaticModel, GlbError> {
    let (document, data) = parse_glb(bytes, None)?;
    let scene = select_scene(&document)?;
    let mut budget = MeshBudget::default();
    let mut parts = Vec::new();
    let mut visited = vec![false; document.nodes().len()];
    for node in scene.nodes() {
        mark_visited(&mut visited, node.index())?;
        if node.children().len() != 0 || node.skin().is_some() {
            return Err(GlbError::Unsupported("expected flat, unskinned nodes"));
        }
        let transform = NodeTransform::prepare(node.transform())?;
        append_node_parts(&node, &transform, data, &mut budget, &mut parts)?;
    }
    let bounds = parts
        .iter()
        .map(|part| part.geometry.bounds)
        .reduce(Aabb::merge)
        .ok_or(GlbError::Unsupported("scene has no triangle primitives"))?;
    Ok(StaticModel { parts, bounds })
}

fn select_scene(document: &Document) -> Result<Scene<'_>, GlbError> {
    let mut scenes = document.scenes();
    document
        .default_scene()
        .or_else(|| scenes.next().filter(|_| scenes.next().is_none()))
        .ok_or(GlbError::Unsupported(
            "expected a default scene or exactly one scene",
        ))
}

fn mark_visited(visited: &mut [bool], index: usize) -> Result<(), GlbError> {
    let seen = visited
        .get_mut(index)
        .ok_or_else(|| GlbError::Document("invalid scene node index".into()))?;
    if std::mem::replace(seen, true) {
        return Err(GlbError::Document(
            "scene references a node more than once".into(),
        ));
    }
    Ok(())
}

fn append_node_parts(
    node: &Node<'_>,
    transform: &NodeTransform,
    data: &[u8],
    budget: &mut MeshBudget,
    parts: &mut Vec<StaticPart>,
) -> Result<(), GlbError> {
    let Some(mesh) = node.mesh() else {
        return Ok(());
    };
    for primitive in mesh.primitives() {
        let primitive_index = primitive.index();
        let geometry = decode_primitive(primitive, data, transform, budget)?;
        parts.push(StaticPart {
            node_index: node.index(),
            mesh_index: mesh.index(),
            primitive_index,
            geometry,
        });
    }
    Ok(())
}
