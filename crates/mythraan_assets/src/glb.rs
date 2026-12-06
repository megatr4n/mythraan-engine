use gltf::{
    Accessor, Document, Semantic,
    accessor::{DataType, Dimensions},
    json::{self, validation::Checked},
    mesh::{Mode, Primitive},
};
use mythraan_math::{aabb::Aabb, glam::Vec3};
use thiserror::Error;

mod model;
mod node;

pub use model::{StaticModel, StaticPart, decode_static_model_glb};
use node::NodeTransform;

pub(crate) const MAX_GLB_BYTES: usize = 16 * 1024 * 1024;
const MAX_MESH_BYTES: usize = 64 * 1024 * 1024;

/// A static vertex with the source node's scene transform applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticVertex {
    /// Right-handed, Y-up position in metres.
    pub position: [f32; 3],
    /// Unit-length surface normal in the same coordinates as the position.
    pub normal: [f32; 3],
    /// First texture coordinates, or zero when the source omits them.
    pub uv: [f32; 2],
}

/// One decoded static triangle primitive, ready for a renderer-specific conversion.
#[derive(Debug, PartialEq)]
pub struct StaticMesh {
    /// Vertices in source accessor order.
    pub vertices: Vec<StaticVertex>,
    /// Triangle indices with source winding preserved through node reflections.
    pub indices: Vec<u32>,
    /// Bounds computed from the decoded positions.
    pub bounds: Aabb,
}

/// A static model could not be imported.
#[derive(Debug, Error)]
pub enum GlbError {
    /// The source or decoded mesh exceeds the import budget.
    #[error("GLB exceeds the {0} byte {1} budget")]
    TooLarge(usize, &'static str),
    /// The binary envelope is malformed.
    #[error("invalid GLB container: {0}")]
    Container(&'static str),
    /// The JSON document or references are malformed.
    #[error("invalid glTF document: {0}")]
    Document(String),
    /// The source requires functionality outside the static triangle importer.
    #[error("unsupported static GLB: {0}")]
    Unsupported(&'static str),
    /// The mesh layout, node transform, or decoded geometry is invalid.
    #[error("invalid GLB geometry: {0}")]
    Geometry(&'static str),
}

/// Decodes a self-contained GLB 2.0 scene with one mesh node and one indexed
/// triangle primitive. The node's TRS or equivalent column-major matrix is
/// baked into the vertices. Matrices must be finite, affine, and decomposable
/// to a translation, rotation, and nonzero scales. Negative scales are
/// supported. The importer corrects triangle winding for reflections.
///
/// Materials are left for the caller. Source normals must have unit squared
/// length within 0.001, and TRS rotations within 0.0002.
///
/// # Errors
/// Returns an error for malformed data, unsupported geometry, or data above the
/// 16 MiB source or 64 MiB decoded mesh budget.
pub fn decode_static_glb(bytes: &[u8]) -> Result<StaticMesh, GlbError> {
    let (document, data) = parse_glb(bytes, Some(check_single_shape))?;
    let (primitive, transform) = only_primitive(&document)?;
    decode_primitive(primitive, data, &transform, &mut MeshBudget::default())
}

type ShapeCheck = fn(&json::Root) -> Result<(), GlbError>;

fn parse_glb(bytes: &[u8], check_shape: Option<ShapeCheck>) -> Result<(Document, &[u8]), GlbError> {
    if bytes.len() > MAX_GLB_BYTES {
        return Err(GlbError::TooLarge(MAX_GLB_BYTES, "source"));
    }
    let (manifest, binary) = split_glb(bytes)?;
    let root: json::Root = json::deserialize::from_slice(manifest)
        .map_err(|error| GlbError::Document(error.to_string()))?;
    check_document(&root, check_shape)?;
    let document =
        Document::from_json(root).map_err(|error| GlbError::Document(error.to_string()))?;
    let buffer = document
        .buffers()
        .next()
        .ok_or(GlbError::Unsupported("one embedded buffer is required"))?;
    let data = binary
        .get(..buffer.length())
        .filter(|_| binary.len() - buffer.length() <= 3)
        .ok_or(GlbError::Geometry(
            "BIN length disagrees with buffer.byteLength",
        ))?;
    for view in document.views() {
        if view.length() == 0
            || data
                .get(view.offset()..)
                .and_then(|tail| tail.get(..view.length()))
                .is_none()
        {
            return Err(GlbError::Geometry(
                "buffer view outside the embedded buffer",
            ));
        }
    }
    Ok((document, data))
}

fn split_glb(bytes: &[u8]) -> Result<(&[u8], &[u8]), GlbError> {
    let Some((header, body)) = bytes.split_first_chunk::<12>() else {
        return Err(GlbError::Container("missing header"));
    };
    let [b'g', b'l', b'T', b'F', 2, 0, 0, 0, a, b, c, d] = *header else {
        return Err(GlbError::Container("expected GLB 2.0"));
    };
    if usize::try_from(u32::from_le_bytes([a, b, c, d])).ok() != Some(bytes.len()) {
        return Err(GlbError::Container("incorrect total length"));
    }
    let (json, body) = chunk(body, b"JSON")?;
    let (binary, trailing) = chunk(body, b"BIN\0")?;
    if !trailing.is_empty() {
        return Err(GlbError::Container("unexpected data after BIN"));
    }
    Ok((json, binary))
}

fn chunk<'a>(data: &'a [u8], tag: &[u8; 4]) -> Result<(&'a [u8], &'a [u8]), GlbError> {
    let Some(([a, b, c, d, w, x, y, z], body)) = data.split_first_chunk::<8>() else {
        return Err(GlbError::Container("missing chunk header"));
    };
    let length = usize::try_from(u32::from_le_bytes([*a, *b, *c, *d]))
        .map_err(|_| GlbError::Container("chunk length exceeds address space"))?;
    if [*w, *x, *y, *z] != *tag || length == 0 || !length.is_multiple_of(4) {
        return Err(GlbError::Container("invalid chunk tag or alignment"));
    }
    body.split_at_checked(length)
        .ok_or(GlbError::Container("truncated chunk"))
}

fn check_document(root: &json::Root, check_shape: Option<ShapeCheck>) -> Result<(), GlbError> {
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
    if !matches!(root.buffers.as_slice(), [buffer] if buffer.uri.is_none()) {
        return Err(GlbError::Unsupported("one embedded buffer is required"));
    }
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

fn check_single_shape(root: &json::Root) -> Result<(), GlbError> {
    let ([scene], [_], [mesh]) = (
        root.scenes.as_slice(),
        root.nodes.as_slice(),
        root.meshes.as_slice(),
    ) else {
        return Err(GlbError::Unsupported(
            "expected one scene, one mesh node, and one primitive",
        ));
    };
    if mesh.primitives.len() != 1 {
        return Err(GlbError::Unsupported("expected one primitive"));
    }
    if scene.nodes.len() != 1 {
        return Err(GlbError::Unsupported(
            "expected one root with one transform representation",
        ));
    }
    Ok(())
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

fn only_primitive(document: &Document) -> Result<(Primitive<'_>, NodeTransform), GlbError> {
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
    let primitive = mesh
        .primitives()
        .next()
        .ok_or(GlbError::Unsupported("mesh has no primitive"))?;
    Ok((primitive, transform))
}

fn decode_primitive(
    primitive: Primitive<'_>,
    data: &[u8],
    transform: &NodeTransform,
    budget: &mut MeshBudget,
) -> Result<StaticMesh, GlbError> {
    if primitive.mode() != Mode::Triangles || primitive.morph_targets().len() != 0 {
        return Err(GlbError::Unsupported(
            "expected triangle geometry without morph targets",
        ));
    }
    use DataType::{F32, U8, U16, U32};
    use Dimensions::{Scalar, Vec2, Vec3 as Triple};

    let position = primitive
        .get(&Semantic::Positions)
        .ok_or(GlbError::Geometry("missing POSITION"))?;
    let normal = primitive
        .get(&Semantic::Normals)
        .ok_or(GlbError::Geometry("missing NORMAL"))?;
    let uv = primitive.get(&Semantic::TexCoords(0));
    let index = primitive
        .indices()
        .ok_or(GlbError::Unsupported("indices are required"))?;
    let vertex_count = position.count();
    if normal.count() != vertex_count
        || uv
            .as_ref()
            .is_some_and(|value| value.count() != vertex_count)
    {
        return Err(GlbError::Geometry("attribute counts differ"));
    }
    if !index.count().is_multiple_of(3) {
        return Err(GlbError::Geometry(
            "triangle index count must be a multiple of three",
        ));
    }
    check_layout(&position, Triple, &[F32])?;
    check_layout(&normal, Triple, &[F32])?;
    if let Some(uv) = &uv {
        check_layout(uv, Vec2, &[F32, U8, U16])?;
    }
    check_layout(&index, Scalar, &[U8, U16, U32])?;

    budget.reserve(vertex_count, index.count())?;

    let reader = primitive.reader(|_| Some(data));
    let mut positions = reader
        .read_positions()
        .ok_or(GlbError::Geometry("unreadable POSITION"))?;
    let mut normals = reader
        .read_normals()
        .ok_or(GlbError::Geometry("unreadable NORMAL"))?;
    let mut tex_coords = if uv.is_some() {
        Some(
            reader
                .read_tex_coords(0)
                .ok_or(GlbError::Geometry("unreadable TEXCOORD_0"))?
                .into_f32(),
        )
    } else {
        None
    };
    let mut vertices = Vec::with_capacity(vertex_count);
    let mut bounds = Aabb {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };
    for _ in 0..vertex_count {
        let position = positions
            .next()
            .ok_or(GlbError::Geometry("truncated POSITION"))?;
        let normal = normals
            .next()
            .ok_or(GlbError::Geometry("truncated NORMAL"))?;
        let uv = match &mut tex_coords {
            Some(coords) => coords
                .next()
                .ok_or(GlbError::Geometry("truncated TEXCOORD_0"))?,
            None => [0.0; 2],
        };
        let p = Vec3::from_array(position);
        let n = Vec3::from_array(normal);
        let normal_squared = n.length_squared();
        if !p.is_finite() || !uv.into_iter().all(f32::is_finite) {
            return Err(GlbError::Geometry("non-finite vertex coordinates"));
        }
        if !normal_squared.is_finite() || (normal_squared - 1.0).abs() > 0.001 {
            return Err(GlbError::Geometry("NORMAL must be a finite unit vector"));
        }
        let p = transform.position(p)?;
        bounds.min = bounds.min.min(p);
        bounds.max = bounds.max.max(p);
        vertices.push(StaticVertex {
            position: p.to_array(),
            normal: transform.normal(n)?.to_array(),
            uv,
        });
    }
    let mut indices: Vec<_> = reader
        .read_indices()
        .ok_or(GlbError::Geometry("unreadable indices"))?
        .into_u32()
        .collect();
    if indices.len() != index.count()
        || indices
            .iter()
            .any(|&value| usize::try_from(value).map_or(true, |vertex| vertex >= vertex_count))
    {
        return Err(GlbError::Geometry(
            "triangle index outside the vertex range",
        ));
    }
    transform.preserve_winding(&mut indices);
    Ok(StaticMesh {
        vertices,
        indices,
        bounds,
    })
}

struct MeshBudget(usize);

impl Default for MeshBudget {
    fn default() -> Self {
        Self(MAX_MESH_BYTES)
    }
}

impl MeshBudget {
    fn reserve(&mut self, vertex_count: usize, index_count: usize) -> Result<(), GlbError> {
        let remaining = vertex_count
            .checked_mul(size_of::<StaticVertex>())
            .zip(index_count.checked_mul(size_of::<u32>()))
            .and_then(|(vertices, indices)| vertices.checked_add(indices))
            .and_then(|bytes| self.0.checked_sub(bytes));
        self.0 = remaining.ok_or(GlbError::TooLarge(MAX_MESH_BYTES, "decoded mesh"))?;
        Ok(())
    }
}

fn check_layout(
    accessor: &Accessor<'_>,
    dimensions: Dimensions,
    types: &[DataType],
) -> Result<(), GlbError> {
    let component = accessor.data_type();
    let vertex = dimensions != Dimensions::Scalar;
    let integer_uv = dimensions == Dimensions::Vec2 && component != DataType::F32;
    if accessor.dimensions() != dimensions
        || !types.contains(&component)
        || accessor.normalized() != integer_uv
    {
        return Err(GlbError::Geometry(
            "unexpected accessor type or normalization",
        ));
    }
    let view = accessor
        .view()
        .ok_or(GlbError::Geometry("accessor has no buffer view"))?;
    let size = accessor.size();
    let stride = view.stride().unwrap_or(size);
    let offset = accessor.offset();
    let end = accessor
        .count()
        .checked_sub(1)
        .and_then(|last| last.checked_mul(stride))
        .and_then(|last| last.checked_add(offset))
        .and_then(|last| last.checked_add(size));
    let aligned = view
        .offset()
        .checked_add(offset)
        .is_some_and(|start| start.is_multiple_of(component.size()));
    if end.is_none_or(|end| end > view.length())
        || stride < size
        || !offset.is_multiple_of(component.size())
        || !aligned
        || (vertex && (!offset.is_multiple_of(4) || !stride.is_multiple_of(4)))
        || (!vertex && view.stride().is_some())
    {
        return Err(GlbError::Geometry("invalid accessor byte range or stride"));
    }
    Ok(())
}
