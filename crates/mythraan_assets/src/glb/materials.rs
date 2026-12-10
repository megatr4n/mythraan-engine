use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use gltf::{
    Semantic,
    json::{self, material::AlphaMode, validation::Checked},
};
use mythraan_core::vfs::DirVfs;
use mythraan_math::aabb::Aabb;
use thiserror::Error;

use crate::{
    DecodedTexture, TextureDecodeError, TextureLoadError, TextureRole,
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

/// Baked static glTF geometry and its opaque metallic-roughness materials.
#[derive(Debug, PartialEq)]
pub struct StaticPbrModel {
    /// Parts in the same scene order as the geometry-only importer.
    pub parts: Vec<StaticPbrPart>,
    /// Bounds enclosing all baked parts.
    pub bounds: Aabb,
}

/// One baked primitive with both its base color and surface response.
#[derive(Debug, PartialEq)]
pub struct StaticPbrPart {
    /// Baked geometry and base color data.
    pub base: StaticMaterialPart,
    /// Authored factors and optional packed data texture.
    pub surface: MetallicRoughness,
}

/// Linear multipliers and optional packed texture for one opaque material.
#[derive(Debug, PartialEq)]
pub struct MetallicRoughness {
    /// Multiplier for the blue channel of the packed texture.
    pub metallic: f32,
    /// Multiplier for the green channel of the packed texture.
    pub roughness: f32,
    /// When absent, both channels sample as one.
    pub texture: Option<MetallicRoughnessTexture>,
}

/// Shared linear data and the sampler for its material reference.
#[derive(Debug, PartialEq)]
pub struct MetallicRoughnessTexture {
    /// Linear RGBA8 pixels with roughness in G and metalness in B.
    pub pixels: Arc<DecodedTexture>,
    /// Filtering and wrapping for the packed map.
    pub sampler: TextureSampler,
}

/// A mounted glTF model or one of its opaque materials failed import.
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
    let (parts, bounds) = load_parts(mount, path, |_, _, _, base| Ok(base))?;
    Ok(StaticMaterialModel { parts, bounds })
}

/// Loads opaque metallic-roughness materials with the mounted base color limits.
///
/// Color and data maps interpret the image bytes in sRGB and linear space.
/// Both maps share the per-model encoded and decoded byte budgets.
///
/// # Errors
/// Returns a model, material, or image error if either texture or a factor is
/// invalid, unsupported, or over budget.
pub fn load_static_pbr_model_gltf(
    mount: &DirVfs,
    path: &str,
) -> Result<StaticPbrModel, GltfMaterialError> {
    let (parts, bounds) = load_parts(mount, path, |images, primitive, material, base| {
        let (metallic, roughness, info) =
            pbr_surface(material).map_err(|reason| part_error(path, &base.primitive, reason))?;
        let texture = images
            .resolve_texture(
                primitive,
                info,
                "metallic-roughness texture requires TEXCOORD_0",
            )
            .map_err(|reason| part_error(path, &base.primitive, reason))?
            .map(|texture| {
                let (pixels, sampler) = images.load_texture(texture, TextureRole::Linear)?;
                Ok::<_, GltfMaterialError>(MetallicRoughnessTexture { pixels, sampler })
            })
            .transpose()?;
        Ok(StaticPbrPart {
            base,
            surface: MetallicRoughness {
                metallic,
                roughness,
                texture,
            },
        })
    })?;
    Ok(StaticPbrModel { parts, bounds })
}

fn load_parts<T>(
    mount: &DirVfs,
    path: &str,
    mut finish: impl FnMut(
        &mut ImageCache<'_>,
        &json::mesh::Primitive,
        Option<&json::material::PbrMetallicRoughness>,
        StaticMaterialPart,
    ) -> Result<T, GltfMaterialError>,
) -> Result<(Vec<T>, Aabb), GltfMaterialError> {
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
            let invalid = |reason| part_error(path, &primitive, reason);
            let (source_primitive, material) =
                source_material(root, &primitive).map_err(invalid)?;
            let base_color_factor = material.map_or([1.0; 4], |value| value.base_color_factor.0);
            if !base_color_factor
                .iter()
                .all(|value| (0.0..=1.0).contains(value))
            {
                return Err(invalid(
                    "base color factor must contain four values in [0, 1]",
                ));
            }
            let base_color_texture = images
                .resolve_texture(
                    source_primitive,
                    material.and_then(|value| value.base_color_texture.as_ref()),
                    "base color texture requires TEXCOORD_0",
                )
                .map_err(invalid)?
                .map(|texture| {
                    let (pixels, sampler) = images.load_texture(texture, TextureRole::Srgb)?;
                    Ok::<_, GltfMaterialError>(BaseColorTexture { pixels, sampler })
                })
                .transpose()?;
            finish(
                &mut images,
                source_primitive,
                material,
                StaticMaterialPart {
                    primitive,
                    base_color_factor,
                    base_color_texture,
                },
            )
        })
        .collect::<Result<Vec<_>, GltfMaterialError>>()?;
    Ok((parts, model.bounds))
}

fn source_material<'a>(
    root: &'a json::Root,
    part: &StaticPart,
) -> Result<
    (
        &'a json::mesh::Primitive,
        Option<&'a json::material::PbrMetallicRoughness>,
    ),
    &'static str,
> {
    let primitive = root
        .meshes
        .get(part.mesh_index)
        .and_then(|mesh| mesh.primitives.get(part.primitive_index))
        .ok_or("missing source primitive")?;
    let Some(index) = primitive.material else {
        return Ok((primitive, None));
    };
    let material = root
        .materials
        .get(index.value())
        .ok_or("missing material")?;
    if material.alpha_mode != Checked::Valid(AlphaMode::Opaque) {
        return Err("only opaque materials are supported");
    }
    Ok((primitive, Some(&material.pbr_metallic_roughness)))
}

fn pbr_surface(
    material: Option<&json::material::PbrMetallicRoughness>,
) -> Result<(f32, f32, Option<&json::texture::Info>), &'static str> {
    let Some(material) = material else {
        return Ok((1.0, 1.0, None));
    };
    let metallic = material.metallic_factor.0;
    let roughness = material.roughness_factor.0;
    if !(0.0..=1.0).contains(&metallic) {
        return Err("metallic factor must be in [0, 1]");
    }
    if !(0.0..=1.0).contains(&roughness) {
        return Err("roughness factor must be in [0, 1]");
    }
    Ok((
        metallic,
        roughness,
        material.metallic_roughness_texture.as_ref(),
    ))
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
    decoded: BTreeMap<(usize, bool), (Arc<DecodedTexture>, String)>,
}

impl<'a> ImageCache<'a> {
    fn resolve_texture(
        &self,
        primitive: &json::mesh::Primitive,
        info: Option<&json::texture::Info>,
        uv_error: &'static str,
    ) -> Result<Option<&'a json::Texture>, &'static str> {
        info.map(|info| {
            if info.tex_coord != 0
                || !primitive
                    .attributes
                    .contains_key(&Checked::Valid(Semantic::TexCoords(0)))
            {
                return Err(uv_error);
            }
            self.source
                .document
                .as_json()
                .textures
                .get(info.index.value())
                .ok_or("missing texture")
        })
        .transpose()
    }

    fn load_texture(
        &mut self,
        texture: &json::Texture,
        role: TextureRole,
    ) -> Result<(Arc<DecodedTexture>, TextureSampler), GltfMaterialError> {
        let root = self.source.document.as_json();
        let sampler = texture
            .sampler
            .and_then(|index| root.samplers.get(index.value()))
            .map_or_else(TextureSampler::default, TextureSampler::from_gltf);
        Ok((self.load_image(texture.source.value(), role)?, sampler))
    }

    fn load_image(
        &mut self,
        index: usize,
        role: TextureRole,
    ) -> Result<Arc<DecodedTexture>, GltfMaterialError> {
        let linear = role == TextureRole::Linear;
        let key = (index, linear);
        if let Some((texture, _)) = self.decoded.get(&key) {
            return Ok(Arc::clone(texture));
        }
        if let Some((texture, location)) = self.decoded.get(&(index, !linear)) {
            let bytes = texture.rgba8().len();
            if bytes > self.rgba8_bytes_left {
                return Err(TextureLoadError::Decode {
                    path: location.clone(),
                    source: TextureDecodeError::ImageLimit,
                }
                .into());
            }
            let texture = Arc::new(texture.copy_with_role(role));
            self.rgba8_bytes_left -= bytes;
            self.decoded
                .insert(key, (Arc::clone(&texture), location.clone()));
            return Ok(texture);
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
        let texture =
            decode_texture_with_budget(&bytes, role, self.rgba8_bytes_left).map_err(|source| {
                TextureLoadError::Decode {
                    path: location.clone(),
                    source,
                }
            })?;
        self.rgba8_bytes_left -= texture.rgba8().len();
        let texture = Arc::new(texture);
        self.decoded.insert(key, (Arc::clone(&texture), location));
        Ok(texture)
    }
}
