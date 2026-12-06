use gltf::{Document, Node, Scene};
use mythraan_math::aabb::Aabb;

use super::{GlbError, MeshBudget, NodeTransform, StaticMesh, decode_primitive, parse_glb};

/// Baked static geometry from one glTF scene.
#[derive(Debug, PartialEq)]
pub struct StaticModel {
    /// Parts in depth-first scene order, then source primitive order at each node.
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
    bake_scene(&document, &[data], &mut MeshBudget::default())
}

pub(super) fn bake_scene(
    document: &Document,
    buffers: &[impl AsRef<[u8]>],
    budget: &mut MeshBudget,
) -> Result<StaticModel, GlbError> {
    let scene = select_scene(document)?;
    let source = document.as_json();
    let roots = &source
        .scenes
        .get(scene.index())
        .ok_or_else(|| GlbError::Document("invalid scene index".into()))?
        .nodes;
    let mut parts = Vec::new();
    let mut visited = vec![false; document.nodes().len()];
    for id in roots {
        mark_visited(&mut visited, id.value())?;
    }
    if source
        .nodes
        .iter()
        .flat_map(|node| node.children.iter().flatten())
        .any(|child| visited.get(child.value()).copied().unwrap_or(false))
    {
        return Err(GlbError::Document(
            "scene lists a child as a root node".into(),
        ));
    }
    visited.fill(false);
    let mut levels = vec![(roots.iter(), None::<NodeTransform>)];
    while let Some((siblings, parent)) = levels.last_mut() {
        let Some(id) = siblings.next() else {
            levels.pop();
            continue;
        };
        let index = id.value();
        mark_visited(&mut visited, index)?;
        let node = document
            .nodes()
            .nth(index)
            .ok_or_else(|| GlbError::Document("invalid scene node index".into()))?;
        if node.skin().is_some() {
            return Err(GlbError::Unsupported("skinned nodes"));
        }
        let local = NodeTransform::prepare(node.transform())?;
        let transform = match parent {
            Some(parent) => parent.compose(local)?,
            None => local,
        };
        append_node_parts(&node, &transform, buffers, budget, &mut parts)?;
        if let Some(children) = source
            .nodes
            .get(index)
            .and_then(|node| node.children.as_deref())
            && !children.is_empty()
        {
            levels.push((children.iter(), Some(transform)));
        }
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
    buffers: &[impl AsRef<[u8]>],
    budget: &mut MeshBudget,
    parts: &mut Vec<StaticPart>,
) -> Result<(), GlbError> {
    let Some(mesh) = node.mesh() else {
        return Ok(());
    };
    for primitive in mesh.primitives() {
        let primitive_index = primitive.index();
        let geometry = decode_primitive(primitive, buffers, transform, budget)?;
        parts.push(StaticPart {
            node_index: node.index(),
            mesh_index: mesh.index(),
            primitive_index,
            geometry,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StaticVertex;

    #[test]
    fn the_geometry_limit_counts_every_baked_instance() {
        let fixture = include_bytes!("../../tests/data/asymmetric.glb");
        let mut binary = gltf::binary::Glb::from_slice(fixture).unwrap();
        let json = std::str::from_utf8(&binary.json)
            .unwrap()
            .replace(
                "\"scenes\":[{\"nodes\":[0]}]",
                "\"scenes\":[{\"nodes\":[0,1]}]",
            )
            .replace(
                "\"nodes\":[{\"mesh\":0}]",
                "\"nodes\":[{\"mesh\":0},{\"mesh\":0}]",
            );
        binary.json = json.into_bytes().into();
        let bytes = binary.to_vec().unwrap();
        let (document, bin) = parse_glb(&bytes, None).unwrap();
        let required = 2 * (3 * size_of::<StaticVertex>() + 3 * size_of::<u32>());
        assert!(matches!(
            bake_scene(
                &document,
                &[bin],
                &mut MeshBudget::with_remaining(required - 1)
            ),
            Err(GlbError::TooLarge(_, "decoded mesh"))
        ));
        let model =
            bake_scene(&document, &[bin], &mut MeshBudget::with_remaining(required)).unwrap();
        assert_eq!(model.parts.len(), 2);
    }
}
