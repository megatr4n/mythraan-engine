use crate::slots::Key;

use super::{Gpu, GpuError};

/// Identifies a two-dimensional color texture.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TextureHandle(pub(super) Key);

/// Identifies a sampler owned by one GPU device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SamplerHandle(pub(super) Key);

/// Color formats supported by the renderer API.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ColorFormat {
    /// Linear RGBA with eight bits per channel.
    Rgba8,
    /// sRGB RGBA with eight bits per channel.
    Rgba8Srgb,
    /// Linear BGRA with eight bits per channel.
    Bgra8,
    /// sRGB BGRA with eight bits per channel.
    Bgra8Srgb,
}

impl ColorFormat {
    pub(super) fn backend(self) -> wgpu::TextureFormat {
        match self {
            Self::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            Self::Rgba8Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            Self::Bgra8 => wgpu::TextureFormat::Bgra8Unorm,
            Self::Bgra8Srgb => wgpu::TextureFormat::Bgra8UnormSrgb,
        }
    }
}

/// The usages required when creating a texture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextureKind {
    /// Uploadable, shader-readable texture.
    Sampled,
    /// Also usable as a render color attachment.
    ColorTarget,
}

/// Sampling between neighboring texels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sampling {
    /// Select the nearest texel.
    Nearest,
    /// Interpolate neighboring texels.
    Linear,
}

impl Gpu {
    /// Creates a single-mip, two-dimensional color texture.
    pub async fn create_texture(
        &mut self,
        [width, height]: [u32; 2],
        format: ColorFormat,
        kind: TextureKind,
    ) -> Result<TextureHandle, GpuError> {
        let maximum = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > maximum || height > maximum {
            return Err(GpuError::InvalidDescriptor(
                "texture extent outside device limits",
            ));
        }
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        if kind == TextureKind::ColorTarget {
            usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
        }
        let format = format.backend();
        if !self
            .adapter
            .get_texture_format_features(format)
            .allowed_usages
            .contains(usage)
        {
            return Err(GpuError::Unsupported(
                "requested color texture format or usage",
            ));
        }
        let texture = self
            .checked(|device| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            })
            .await?;
        Ok(TextureHandle(self.textures.insert(texture)))
    }

    /// Invalidates a texture handle and defers GPU release.
    pub fn destroy_texture(&mut self, handle: &TextureHandle) -> Result<(), GpuError> {
        self.check_status()?;
        if !self.textures.retire(&handle.0, self.submissions.latest()) {
            return Err(GpuError::InvalidHandle("texture"));
        }
        self.collect_retired();
        Ok(())
    }

    /// Creates a clamp-to-edge sampler.
    pub async fn create_sampler(&mut self, sampling: Sampling) -> Result<SamplerHandle, GpuError> {
        let filter = match sampling {
            Sampling::Nearest => wgpu::FilterMode::Nearest,
            Sampling::Linear => wgpu::FilterMode::Linear,
        };
        let sampler = self
            .checked(|device| {
                device.create_sampler(&wgpu::SamplerDescriptor {
                    mag_filter: filter,
                    min_filter: filter,
                    ..Default::default()
                })
            })
            .await?;
        Ok(SamplerHandle(self.samplers.insert(sampler)))
    }

    /// Invalidates a sampler handle and defers GPU release.
    pub fn destroy_sampler(&mut self, handle: &SamplerHandle) -> Result<(), GpuError> {
        self.check_status()?;
        if !self.samplers.retire(&handle.0, self.submissions.latest()) {
            return Err(GpuError::InvalidHandle("sampler"));
        }
        self.collect_retired();
        Ok(())
    }
}
