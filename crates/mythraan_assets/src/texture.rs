use std::io::{self, Cursor};

use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use mythraan_core::vfs::DirVfs;
use thiserror::Error;

const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
const MAX_DIMENSION: u32 = 4096;
const MAX_PIXEL_BYTES: u64 = 128 * 1024 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

const JPEG_SIGNATURE: &[u8] = b"\xff\xd8\xff";

/// Interpretation of decoded RGB channels when the texture is sampled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextureRole {
    /// sRGB color, such as base color or emissive. Alpha remains linear.
    Srgb,
    /// Linear data, such as normals, metallic-roughness or occlusion.
    Linear,
}

/// Contiguous, row-major RGBA8 pixels with an explicit sampling role.
#[derive(Debug, Eq, PartialEq)]
pub struct DecodedTexture {
    extent: [u32; 2],
    role: TextureRole,
    rgba8: Vec<u8>,
}

impl DecodedTexture {
    /// Returns width and height in pixels.
    pub fn extent(&self) -> [u32; 2] {
        self.extent
    }

    /// Returns the sampling role supplied to the decoder.
    pub fn role(&self) -> TextureRole {
        self.role
    }

    /// Returns four bytes per pixel in RGBA order, starting at the top-left.
    pub fn rgba8(&self) -> &[u8] {
        &self.rgba8
    }

    pub(crate) fn copy_with_role(&self, role: TextureRole) -> Self {
        Self {
            extent: self.extent,
            role,
            rgba8: self.rgba8.clone(),
        }
    }
}

/// A source texture could not be decoded within the import limits.
#[derive(Debug, Error)]
pub enum TextureDecodeError {
    /// The source exceeds the encoded byte limit.
    #[error("texture source exceeds {MAX_SOURCE_BYTES} bytes")]
    SourceTooLarge,
    /// The byte signature does not identify a supported texture format.
    #[error("unsupported texture format")]
    UnsupportedFormat,
    /// The dimensions or pixel allocation exceed the import limits.
    #[error("texture dimensions or pixel allocation exceed the import limits")]
    ImageLimit,
    /// The decoder rejected the texture.
    #[error("could not decode texture: {0}")]
    Decode(String),
}

/// Decodes a PNG or JPEG texture and tags its channels for sampling.
///
/// The source is limited to 16 MiB and each image axis to 4096 pixels.
/// The decoded RGBA8 pixels take at most 64 MiB. The combined native and
/// converted pixel buffers are limited to 128 MiB, with a separate best-effort
/// allocation limit for codec internals.
///
/// The role does not change the pixel values. Higher precision PNG samples
/// are reduced to eight bits. Embedded color profiles are not applied.
///
/// # Errors
/// Returns an error for unsupported formats, malformed sources or exceeded
/// import limits.
pub fn decode_texture(
    bytes: &[u8],
    role: TextureRole,
) -> Result<DecodedTexture, TextureDecodeError> {
    decode_texture_with_budget(bytes, role, usize::MAX)
}

pub(crate) fn decode_texture_with_budget(
    bytes: &[u8],
    role: TextureRole,
    max_rgba8_bytes: usize,
) -> Result<DecodedTexture, TextureDecodeError> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(TextureDecodeError::SourceTooLarge);
    }

    let format = texture_format(bytes).ok_or(TextureDecodeError::UnsupportedFormat)?;

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_PIXEL_BYTES);

    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    check_pixel_budget(width, height, decoder.color_type(), max_rgba8_bytes)?;

    let rgba8 = DynamicImage::from_decoder(decoder)
        .map_err(decode_error)?
        .into_rgba8()
        .into_raw();

    Ok(DecodedTexture {
        extent: [width, height],
        role,
        rgba8,
    })
}

pub(crate) fn texture_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(PNG_SIGNATURE) {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(JPEG_SIGNATURE) {
        Some(ImageFormat::Jpeg)
    } else {
        None
    }
}

fn check_pixel_budget(
    width: u32,
    height: u32,
    color: ColorType,
    max_rgba8_bytes: usize,
) -> Result<(), TextureDecodeError> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(TextureDecodeError::ImageLimit);
    }

    let pixels = u64::from(width) * u64::from(height);
    let native_bytes_per_pixel = u64::from(color.bytes_per_pixel());
    // DynamicImage reuses RGBA8 storage. Other layouts require a second buffer
    // until conversion completes.
    let conversion_bytes_per_pixel = if color == ColorType::Rgba8 { 0 } else { 4 };
    if pixels * 4 > max_rgba8_bytes as u64
        || pixels * (native_bytes_per_pixel + conversion_bytes_per_pixel) > MAX_PIXEL_BYTES
    {
        return Err(TextureDecodeError::ImageLimit);
    }

    Ok(())
}

fn decode_error(error: image::ImageError) -> TextureDecodeError {
    match error {
        image::ImageError::Limits(_) => TextureDecodeError::ImageLimit,
        _ => TextureDecodeError::Decode(error.to_string()),
    }
}

/// A texture could not be read or decoded from the project mount.
#[derive(Debug, Error)]
pub enum TextureLoadError {
    /// The mount or filesystem refused the read.
    #[error("could not read texture '{path}': {source}")]
    Read {
        /// Requested virtual path.
        path: String,
        /// Underlying mount or I/O failure.
        source: io::Error,
    },
    /// The file bytes could not be decoded as a texture.
    #[error("could not import texture '{path}': {source}")]
    Decode {
        /// Requested virtual path.
        path: String,
        /// Underlying decoder or import limit failure.
        source: TextureDecodeError,
    },
}

/// Loads a texture at a relative path under the mounted project directory.
///
/// The mount enforces the 16 MiB source limit while reading. The decoder
/// identifies the format by its byte signature.
///
/// # Errors
/// Returns a path-bearing read or decode error on failure.
pub fn load_texture(
    mount: &DirVfs,
    path: &str,
    role: TextureRole,
) -> Result<DecodedTexture, TextureLoadError> {
    let bytes = mount
        .read_bounded(path, MAX_SOURCE_BYTES)
        .map_err(|source| TextureLoadError::Read {
            path: path.into(),
            source,
        })?;
    decode_texture(&bytes, role).map_err(|source| TextureLoadError::Decode {
        path: path.into(),
        source,
    })
}

#[cfg(test)]
mod tests;
