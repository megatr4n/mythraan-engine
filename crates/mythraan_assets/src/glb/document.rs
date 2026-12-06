use gltf::{
    Document, Semantic,
    json::{self, validation::Checked},
};

use super::GlbError;

pub(super) type ShapeCheck = fn(&json::Root) -> Result<(), GlbError>;

pub(super) fn parse_document(
    manifest: &[u8],
    check_shape: Option<ShapeCheck>,
    check_buffers: impl FnOnce(&json::Root) -> Result<(), GlbError>,
) -> Result<Document, GlbError> {
    let root: json::Root = json::deserialize::from_slice(manifest)
        .map_err(|error| GlbError::Document(error.to_string()))?;
    check_document(&root, check_shape, check_buffers)?;
    Document::from_json(root).map_err(|error| GlbError::Document(error.to_string()))
}

fn check_document(
    root: &json::Root,
    check_shape: Option<ShapeCheck>,
    check_buffers: impl FnOnce(&json::Root) -> Result<(), GlbError>,
) -> Result<(), GlbError> {
    if root.asset.version != "2.0"
        || root
            .asset
            .min_version
            .as_deref()
            .is_some_and(|version| version != "2.0")
    {
        return Err(GlbError::Unsupported("expected glTF 2.0 asset"));
    }
    if !root.extensions_required.is_empty() {
        return Err(GlbError::Unsupported("required extensions"));
    }
    check_buffers(root)?;
    if let Some(check) = check_shape {
        check(root)?;
    }
    if root.nodes.iter().any(|node| {
        node.matrix.is_some()
            && (node.translation.is_some() || node.rotation.is_some() || node.scale.is_some())
    }) {
        return Err(GlbError::Unsupported(
            "expected one root with one transform representation",
        ));
    }
    check_accessors(root)
}

fn check_accessors(root: &json::Root) -> Result<(), GlbError> {
    // The upstream POSITION validation hook indexes this reference before it checks it.
    for primitive in root.meshes.iter().flat_map(|mesh| &mesh.primitives) {
        let position = primitive
            .attributes
            .get(&Checked::Valid(Semantic::Positions));
        if position.is_none_or(|index| index.value() >= root.accessors.len()) {
            return Err(GlbError::Document(
                "missing or invalid POSITION reference".into(),
            ));
        }
    }
    if root
        .accessors
        .iter()
        .any(|accessor| accessor.sparse.is_some())
    {
        return Err(GlbError::Unsupported("sparse accessors"));
    }
    Ok(())
}
