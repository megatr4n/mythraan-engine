use crate::{ColorFormat, slots::Key};

use super::{Gpu, GpuError};

/// Identifies a two-dimensional color texture.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TextureHandle(pub(super) Key);

/// Identifies a sampler owned by one GPU device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SamplerHandle(pub(super) Key);

pub(super) struct ColorTexture {
    inner: wgpu::Texture,
    pub(super) attachment: Option<wgpu::TextureView>,
}

impl std::ops::Deref for ColorTexture {
    type Target = wgpu::Texture;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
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
        size: [u32; 2],
        format: ColorFormat,
        kind: TextureKind,
    ) -> Result<TextureHandle, GpuError> {
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        if kind == TextureKind::ColorTarget {
            usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
        }
        self.create_color_texture(size, format, usage, 1).await
    }

    /// Allocates an sRGB RGBA8 render target with CPU copy support.
    pub async fn create_readback_target(
        &mut self,
        size: [u32; 2],
    ) -> Result<TextureHandle, GpuError> {
        self.create_color_texture(
            size,
            ColorFormat::Rgba8Srgb,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            1,
        )
        .await
    }

    /// Allocates a four-sample color attachment with hardware resolve support.
    pub async fn create_color_msaa4(
        &mut self,
        size: [u32; 2],
        format: ColorFormat,
    ) -> Result<TextureHandle, GpuError> {
        self.check_msaa4(format, crate::DepthFormat::Depth32Float)?;
        self.create_color_texture(size, format, wgpu::TextureUsages::RENDER_ATTACHMENT, 4)
            .await
    }

    async fn create_color_texture(
        &mut self,
        [width, height]: [u32; 2],
        format: ColorFormat,
        usage: wgpu::TextureUsages,
        samples: u32,
    ) -> Result<TextureHandle, GpuError> {
        self.check_status()?;
        let maximum = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > maximum || height > maximum {
            return Err(GpuError::InvalidDescriptor(
                "texture extent outside device limits",
            ));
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
                let inner = device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                });
                let attachment = usage
                    .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
                    .then(|| inner.create_view(&Default::default()));
                ColorTexture { inner, attachment }
            })
            .await?;
        self.check_handle_status()?;
        Ok(TextureHandle(self.textures.insert(texture)))
    }

    /// Invalidates a texture handle and defers GPU release.
    pub fn destroy_texture(&mut self, handle: &TextureHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "texture", |gpu| &mut gpu.textures)
    }

    /// Creates a clamp-to-edge sampler.
    pub async fn create_sampler(&mut self, sampling: Sampling) -> Result<SamplerHandle, GpuError> {
        self.make_sampler(sampling, None).await
    }

    /// Creates a nearest, clamp-to-edge forward-depth comparison sampler.
    pub async fn create_shadow_sampler(&mut self) -> Result<SamplerHandle, GpuError> {
        if !self.shadow_capabilities()?.supports(1) {
            return Err(GpuError::Unsupported("depth comparison sampling"));
        }
        self.make_sampler(Sampling::Nearest, Some(wgpu::CompareFunction::LessEqual))
            .await
    }

    async fn make_sampler(
        &mut self,
        sampling: Sampling,
        compare: Option<wgpu::CompareFunction>,
    ) -> Result<SamplerHandle, GpuError> {
        self.check_status()?;
        let filter = match sampling {
            Sampling::Nearest => wgpu::FilterMode::Nearest,
            Sampling::Linear => wgpu::FilterMode::Linear,
        };
        let sampler = self
            .checked(|device| {
                device.create_sampler(&wgpu::SamplerDescriptor {
                    compare,
                    mag_filter: filter,
                    min_filter: filter,
                    ..Default::default()
                })
            })
            .await?;
        self.check_handle_status()?;
        Ok(SamplerHandle(self.samplers.insert(sampler)))
    }

    /// Invalidates a sampler handle and defers GPU release.
    pub fn destroy_sampler(&mut self, handle: &SamplerHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "sampler", |gpu| &mut gpu.samplers)
    }
}
