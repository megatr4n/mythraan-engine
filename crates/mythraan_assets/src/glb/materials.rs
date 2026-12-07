use gltf::json::{self, material::AlphaMode, validation::Checked};
use mythraan_core::vfs::DirVfs;
use mythraan_math::aabb::Aabb;
use thiserror::Error;

use super::{GltfLoadError, StaticPart, external::read_gltf_source};

/// Baked static glTF parts paired with their base color materials.
#[derive(Debug, PartialEq)]
pub struct StaticMaterialModel {
    /// Parts in the same scene order as the geometry-only importer.
    pub parts: Vec<StaticMaterialPart>,
    /// Bounds enclosing every baked part.
    pub bounds: Aabb,
}

/// One baked primitive with the base color from its source material.
#[derive(Debug, PartialEq)]
pub struct StaticMaterialPart {
    /// Baked geometry and the original node, mesh, and primitive indices.
    pub primitive: StaticPart,
    /// Linear RGBA multiplier, with the glTF default of white.
    pub base_color_factor: [f32; 4],
}

/// A mounted glTF model or one of its base color materials failed import.
#[derive(Debug, Error)]
pub enum GltfMaterialError {
    /// The document, buffers, or geometry failed to load.
    #[error(transparent)]
    Model(#[from] GltfLoadError),
    /// The source primitive refers to malformed or unsupported material data.
    #[error("invalid material for glTF '{path}', mesh {mesh}, primitive {primitive}: {reason}")]
    Primitive {
        /// Manifest path under the project mount.
        path: String,
        /// Mesh index in the source document.
        mesh: usize,
        /// Primitive index within the source mesh.
        primitive: usize,
        /// Reason the material could not be imported.
        reason: &'static str,
    },
}

/// Loads a static glTF scene and its opaque base color factors from a project mount.
///
/// # Errors
/// Returns an error for source, geometry, or material data outside the supported
/// subset, including alpha blending, alpha masking, and base color textures.
pub fn load_static_material_model_gltf(
    mount: &DirVfs,
    path: &str,
) -> Result<StaticMaterialModel, GltfMaterialError> {
    let source = read_gltf_source(mount, path)?;
    let model = source.bake(path)?;
    let root = source.document.as_json();
    let parts = model
        .parts
        .into_iter()
        .map(|primitive| {
            let base_color_factor = base_color(root, &primitive)
                .map_err(|reason| part_error(path, &primitive, reason))?;
            Ok(StaticMaterialPart {
                primitive,
                base_color_factor,
            })
        })
        .collect::<Result<Vec<_>, GltfMaterialError>>()?;
    Ok(StaticMaterialModel {
        parts,
        bounds: model.bounds,
    })
}

fn base_color(root: &json::Root, part: &StaticPart) -> Result<[f32; 4], &'static str> {
    let primitive = root
        .meshes
        .get(part.mesh_index)
        .and_then(|mesh| mesh.primitives.get(part.primitive_index))
        .ok_or("missing source primitive")?;
    let Some(index) = primitive.material else {
        return Ok([1.0; 4]);
    };
    let material = root
        .materials
        .get(index.value())
        .ok_or("missing material")?;
    if material.alpha_mode != Checked::Valid(AlphaMode::Opaque) {
        return Err("only opaque materials are supported");
    }
    let base = &material.pbr_metallic_roughness;
    if base.base_color_texture.is_some() {
        return Err("base color textures are unsupported");
    }
    let factor = base.base_color_factor.0;
    if !factor.iter().all(|value| (0.0..=1.0).contains(value)) {
        return Err("base color factor must contain four values in [0, 1]");
    }
    Ok(factor)
}

fn part_error(path: &str, part: &StaticPart, reason: &'static str) -> GltfMaterialError {
    GltfMaterialError::Primitive {
        path: path.into(),
        mesh: part.mesh_index,
        primitive: part.primitive_index,
        reason,
    }
}
