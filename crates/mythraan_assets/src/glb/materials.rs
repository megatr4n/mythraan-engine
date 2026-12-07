use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use gltf::{
    Semantic,
    json::{self, material::AlphaMode, validation::Checked},
};
use mythraan_core::vfs::DirVfs;
use mythraan_math::aabb::Aabb;
use thiserror::Error;

use crate::{
    DecodedTexture, TextureLoadError, TextureRole,
    texture::{decode_texture_with_budget, texture_format},
};

use super::{
    GltfLoadError, MAX_GLB_BYTES, StaticPart, TextureSampler,
    external::{GltfSource, read_gltf_source, resolve_uri},
};

const MAX_RETAINED_TEXTURE_BYTES: usize = 64 * 1024 * 1024;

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
    /// Optional sRGB base color texture and its single-level sampler settings.
    pub base_color_texture: Option<BaseColorTexture>,
}

/// Base color texture data shared across all primitives using the source image.
#[derive(Debug, PartialEq)]
pub struct BaseColorTexture {
    /// Shared sRGB pixel data.
    pub pixels: Arc<DecodedTexture>,
    /// Filtering and wrapping for this particular texture reference.
    pub sampler: TextureSampler,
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
    /// A referenced image has an unsupported source or format declaration.
    #[error("invalid image {image} in glTF '{path}': {reason}")]
    ImageSource {
        /// Manifest path under the project mount.
        path: String,
        /// Image index in the source document.
        image: usize,
        /// Reason the image source could not be used.
        reason: &'static str,
    },
    /// A referenced image could not be read or decoded within its limits.
    #[error(transparent)]
    Image(#[from] TextureLoadError),
}

/// Loads a mounted static glTF scene with opaque base colors and PNG/JPEG images.
///
/// Images may use relative file URIs or a buffer view and MIME type.
/// Textured primitives must supply `TEXCOORD_0`. The manifest, declared buffers,
/// and referenced external images share a 16 MiB encoded source limit. Unique
/// decoded images share a 64 MiB retained RGBA8 limit.
///
/// # Errors
/// Returns an error for unsupported or invalid geometry, materials, image paths,
/// or image data, including any source or pixel budget violation.
pub fn load_static_material_model_gltf(
    mount: &DirVfs,
    path: &str,
) -> Result<StaticMaterialModel, GltfMaterialError> {
    let source = read_gltf_source(mount, path)?;
    let model = source.bake(path)?;
    let root = source.document.as_json();
    let mut images = ImageCache {
        mount,
        manifest: path,
        source: &source,
        external_bytes_left: MAX_GLB_BYTES - source.encoded_bytes,
        rgba8_bytes_left: MAX_RETAINED_TEXTURE_BYTES,
        decoded: BTreeMap::new(),
    };
    let parts = model
        .parts
        .into_iter()
        .map(|primitive| {
            let (base_color_factor, texture) = base_color(root, &primitive)
                .map_err(|reason| part_error(path, &primitive, reason))?;
            let base_color_texture = texture
                .map(|texture| images.load_texture(texture))
                .transpose()?;
            Ok(StaticMaterialPart {
                primitive,
                base_color_factor,
                base_color_texture,
            })
        })
        .collect::<Result<Vec<_>, GltfMaterialError>>()?;
    Ok(StaticMaterialModel {
        parts,
        bounds: model.bounds,
    })
}

fn base_color<'a>(
    root: &'a json::Root,
    part: &StaticPart,
) -> Result<([f32; 4], Option<&'a json::Texture>), &'static str> {
    let primitive = root
        .meshes
        .get(part.mesh_index)
        .and_then(|mesh| mesh.primitives.get(part.primitive_index))
        .ok_or("missing source primitive")?;
    let Some(index) = primitive.material else {
        return Ok(([1.0; 4], None));
    };
    let material = root
        .materials
        .get(index.value())
        .ok_or("missing material")?;
    if material.alpha_mode != Checked::Valid(AlphaMode::Opaque) {
        return Err("only opaque materials are supported");
    }
    let base = &material.pbr_metallic_roughness;
    let factor = base.base_color_factor.0;
    if !factor.iter().all(|value| (0.0..=1.0).contains(value)) {
        return Err("base color factor must contain four values in [0, 1]");
    }
    let texture = base
        .base_color_texture
        .as_ref()
        .map(|info| {
            if info.tex_coord != 0
                || !primitive
                    .attributes
                    .contains_key(&Checked::Valid(Semantic::TexCoords(0)))
            {
                return Err("base color texture requires TEXCOORD_0");
            }
            root.textures
                .get(info.index.value())
                .ok_or("missing texture")
        })
        .transpose()?;
    Ok((factor, texture))
}

fn part_error(path: &str, part: &StaticPart, reason: &'static str) -> GltfMaterialError {
    GltfMaterialError::Primitive {
        path: path.into(),
        mesh: part.mesh_index,
        primitive: part.primitive_index,
        reason,
    }
}

struct ImageCache<'a> {
    mount: &'a DirVfs,
    manifest: &'a str,
    source: &'a GltfSource,
    external_bytes_left: usize,
    rgba8_bytes_left: usize,
    decoded: BTreeMap<usize, Arc<DecodedTexture>>,
}

impl ImageCache<'_> {
    fn load_texture(
        &mut self,
        texture: &json::Texture,
    ) -> Result<BaseColorTexture, GltfMaterialError> {
        let root = self.source.document.as_json();
        let sampler = texture
            .sampler
            .and_then(|index| root.samplers.get(index.value()))
            .map_or_else(TextureSampler::default, TextureSampler::from_gltf);
        let pixels = self.load_image(texture.source.value())?;
        Ok(BaseColorTexture { pixels, sampler })
    }

    fn load_image(&mut self, index: usize) -> Result<Arc<DecodedTexture>, GltfMaterialError> {
        if let Some(texture) = self.decoded.get(&index) {
            return Ok(Arc::clone(texture));
        }
        let invalid = |reason| GltfMaterialError::ImageSource {
            path: self.manifest.into(),
            image: index,
            reason,
        };
        let image = self
            .source
            .document
            .as_json()
            .images
            .get(index)
            .ok_or_else(|| invalid("missing image"))?;
        let (bytes, location) = match (image.uri.as_deref(), image.buffer_view) {
            (Some(uri), None) => {
                let path = resolve_uri(self.manifest, uri)
                    .ok_or_else(|| invalid("image URI must resolve inside the project mount"))?;
                let bytes = self
                    .mount
                    .read_bounded(&path, self.external_bytes_left)
                    .map_err(|source| TextureLoadError::Read {
                        path: path.clone(),
                        source,
                    })?;
                self.external_bytes_left -= bytes.len();
                (Cow::Owned(bytes), path)
            }
            (None, Some(view)) if image.mime_type.is_some() => {
                let bytes = self
                    .source
                    .view_bytes(view.value())
                    .ok_or_else(|| invalid("image view is outside its declared buffer"))?;
                (
                    Cow::Borrowed(bytes),
                    format!("{} (image {index})", self.manifest),
                )
            }
            _ => {
                return Err(invalid(
                    "expected one image URI or one buffer view with a MIME type",
                ));
            }
        };

        if let Some(mime) = &image.mime_type
            && texture_format(&bytes).map(|format| format.to_mime_type()) != Some(mime.0.as_str())
        {
            return Err(invalid(
                "image MIME type does not match encoded PNG or JPEG data",
            ));
        }
        let texture = decode_texture_with_budget(&bytes, TextureRole::Srgb, self.rgba8_bytes_left)
            .map_err(|source| TextureLoadError::Decode {
                path: location,
                source,
            })?;
        self.rgba8_bytes_left -= texture.rgba8().len();
        let texture = Arc::new(texture);
        self.decoded.insert(index, Arc::clone(&texture));
        Ok(texture)
    }
}
