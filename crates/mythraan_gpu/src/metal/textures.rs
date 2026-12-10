use crate::{ColorFormat, slots::Key};

use super::{Gpu, GpuError};

/// Identifies a color texture owned by one GPU device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TextureHandle(pub(super) Key);

/// Identifies a sampler owned by one GPU device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SamplerHandle(pub(super) Key);

pub(super) struct ColorTexture {
    inner: wgpu::Texture,
    pub(super) attachment: Option<wgpu::TextureView>,
    pub(super) cube: Option<wgpu::TextureView>,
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
            Self::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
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
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Sampling {
    /// Select the nearest texel.
    Nearest,
    /// Interpolate neighboring texels.
    Linear,
}

/// Addressing outside the normalized coordinates of a color texture.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SamplerAddress {
    /// Sample the edge texel.
    ClampToEdge,
    /// Tile the texture.
    Repeat,
    /// Tile the texture, reversing every other tile.
    MirroredRepeat,
}

/// Single-mip color sampler settings.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ColorSamplerDesc {
    /// Addressing modes for U and V, in that order.
    pub address: [SamplerAddress; 2],
    /// Texel filtering when the texture shrinks.
    pub min_filter: Sampling,
    /// Texel filtering when the texture grows.
    pub mag_filter: Sampling,
}

impl ColorSamplerDesc {
    /// Clamps both axes and uses the given filter for both scale directions.
    pub const fn clamped(filter: Sampling) -> Self {
        Self {
            address: [SamplerAddress::ClampToEdge; 2],
            min_filter: filter,
            mag_filter: filter,
        }
    }

    fn backend(self, compare: Option<wgpu::CompareFunction>) -> wgpu::SamplerDescriptor<'static> {
        let address = |mode| match mode {
            SamplerAddress::ClampToEdge => wgpu::AddressMode::ClampToEdge,
            SamplerAddress::Repeat => wgpu::AddressMode::Repeat,
            SamplerAddress::MirroredRepeat => wgpu::AddressMode::MirrorRepeat,
        };
        let filter = |mode| match mode {
            Sampling::Nearest => wgpu::FilterMode::Nearest,
            Sampling::Linear => wgpu::FilterMode::Linear,
        };
        wgpu::SamplerDescriptor {
            address_mode_u: address(self.address[0]),
            address_mode_v: address(self.address[1]),
            min_filter: filter(self.min_filter),
            mag_filter: filter(self.mag_filter),
            compare,
            ..Default::default()
        }
    }
}

impl Gpu {
    /// Creates the single-sample linear attachment used by HDR scene rendering.
    ///
    /// # Errors
    /// Returns an error if the device cannot render to and sample the format
    /// or the extent exceeds its texture limits.
    pub async fn create_hdr_color(&mut self, size: [u32; 2]) -> Result<TextureHandle, GpuError> {
        self.create_color_texture(
            size,
            ColorFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            1,
        )
        .await
    }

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
                ColorTexture {
                    inner,
                    attachment,
                    cube: None,
                }
            })
            .await?;
        self.check_handle_status()?;
        Ok(TextureHandle(self.textures.insert(texture)))
    }

    /// Invalidates a texture handle and defers GPU release.
    pub fn destroy_texture(&mut self, handle: &TextureHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "texture", |gpu| &mut gpu.textures)
    }

    /// Creates a linear RGBA8 cubemap with a power-of-two edge.
    ///
    /// Bytes are tightly packed, largest mip first. Within each mip the
    /// six faces are ordered +X, -X, +Y, -Y, +Z, -Z.
    pub async fn create_rgba8_cube(
        &mut self,
        edge: u32,
        mips: u32,
        bytes: &[u8],
    ) -> Result<TextureHandle, GpuError> {
        self.check_status()?;
        let limits = self.device.limits();
        if edge > limits.max_texture_dimension_2d || limits.max_texture_array_layers < 6 {
            return Err(GpuError::Unsupported("color cubemap extent or layers"));
        }
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let support = self.adapter.get_texture_format_features(format);
        if !support.allowed_usages.contains(usage)
            || !support
                .flags
                .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
        {
            return Err(GpuError::Unsupported("filterable linear color cubemap"));
        }
        let lengths = cube_mip_lengths(edge, mips)
            .filter(|lengths| {
                lengths
                    .iter()
                    .try_fold(0_usize, |sum, &len| sum.checked_add(len))
                    == Some(bytes.len())
            })
            .ok_or(GpuError::InvalidDescriptor(
                "invalid cubemap extent, mip count or byte length",
            ))?;
        let extent = |width| wgpu::Extent3d {
            width,
            height: width,
            depth_or_array_layers: 6,
        };
        let texture = self
            .checked(|device| {
                let inner = device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: extent(edge),
                    mip_level_count: mips,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                });
                let mut rest = bytes;
                for (mip, len) in (0..mips).zip(lengths) {
                    let (pixels, tail) = rest.split_at(len);
                    rest = tail;
                    let width = edge >> mip;
                    self.queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &inner,
                            mip_level: mip,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        pixels,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(width * 4),
                            rows_per_image: Some(width),
                        },
                        extent(width),
                    );
                }
                let cube = inner.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::Cube),
                    ..Default::default()
                });
                ColorTexture {
                    inner,
                    attachment: None,
                    cube: Some(cube),
                }
            })
            .await?;
        self.check_handle_status()?;
        Ok(TextureHandle(self.textures.insert(texture)))
    }

    /// Creates a clamp-to-edge sampler that filters between mip levels.
    pub async fn create_trilinear_sampler(&mut self) -> Result<SamplerHandle, GpuError> {
        let mut desc = ColorSamplerDesc::clamped(Sampling::Linear).backend(None);
        desc.mipmap_filter = wgpu::MipmapFilterMode::Linear;
        self.make_sampler(desc).await
    }

    /// Creates a clamp-to-edge sampler.
    pub async fn create_sampler(&mut self, sampling: Sampling) -> Result<SamplerHandle, GpuError> {
        self.create_color_sampler(ColorSamplerDesc::clamped(sampling))
            .await
    }

    /// Creates a color sampler with independent U/V addressing and min/mag filtering.
    pub async fn create_color_sampler(
        &mut self,
        desc: ColorSamplerDesc,
    ) -> Result<SamplerHandle, GpuError> {
        self.make_sampler(desc.backend(None)).await
    }

    /// Creates a nearest, clamp-to-edge forward-depth comparison sampler.
    pub async fn create_shadow_sampler(&mut self) -> Result<SamplerHandle, GpuError> {
        if !self.shadow_capabilities()?.supports(1) {
            return Err(GpuError::Unsupported("depth comparison sampling"));
        }
        let desc = ColorSamplerDesc::clamped(Sampling::Nearest);
        self.make_sampler(desc.backend(Some(wgpu::CompareFunction::LessEqual)))
            .await
    }

    async fn make_sampler(
        &mut self,
        desc: wgpu::SamplerDescriptor<'_>,
    ) -> Result<SamplerHandle, GpuError> {
        self.check_status()?;
        let sampler = self.checked(|device| device.create_sampler(&desc)).await?;
        self.check_handle_status()?;
        Ok(SamplerHandle(self.samplers.insert(sampler)))
    }

    /// Invalidates a sampler handle and defers GPU release.
    pub fn destroy_sampler(&mut self, handle: &SamplerHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "sampler", |gpu| &mut gpu.samplers)
    }
}

fn cube_mip_lengths(edge: u32, mips: u32) -> Option<Vec<usize>> {
    if !edge.is_power_of_two() || mips == 0 || mips > edge.ilog2() + 1 {
        return None;
    }
    (0..mips)
        .map(|mip| {
            let width = (edge >> mip) as usize;
            width.checked_mul(width)?.checked_mul(24)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_sampler_maps_independent_axes_and_filters() {
        let desc = ColorSamplerDesc {
            address: [SamplerAddress::Repeat, SamplerAddress::MirroredRepeat],
            min_filter: Sampling::Nearest,
            mag_filter: Sampling::Linear,
        }
        .backend(None);
        assert_eq!(desc.address_mode_u, wgpu::AddressMode::Repeat);
        assert_eq!(desc.address_mode_v, wgpu::AddressMode::MirrorRepeat);
        assert_eq!(desc.min_filter, wgpu::FilterMode::Nearest);
        assert_eq!(desc.mag_filter, wgpu::FilterMode::Linear);
        assert_eq!(desc.compare, None);
    }
}

#[cfg(test)]
mod cube_tests {
    use super::*;
    use crate::{BindGroupEntry, Binding, BindingKind, BindingLayout, Visibility};

    #[test]
    fn cube_upload_counts_every_face_and_mip() {
        assert_eq!(cube_mip_lengths(4, 3).unwrap(), [384, 96, 24]);
        assert!(cube_mip_lengths(0, 1).is_none());
        assert!(cube_mip_lengths(3, 2).is_none());
        assert!(cube_mip_lengths(4, 4).is_none());
        assert!(cube_mip_lengths(4, 0).is_none());
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn cube_texture_requires_cube_binding_and_exact_upload() -> Result<(), GpuError> {
        crate::model_test::adapter::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            assert!(matches!(
                gpu.create_rgba8_cube(2, 2, &[0; 119]).await,
                Err(GpuError::InvalidDescriptor(_))
            ));
            let cube = gpu.create_rgba8_cube(2, 2, &[0; 120]).await?;
            let layout = |kind| {
                [BindingLayout {
                    binding: 0,
                    kind,
                    visibility: Visibility::Graphics,
                }]
            };
            let entries = [BindGroupEntry {
                binding: 0,
                resource: Binding::CubeTexture(&cube),
            }];
            let cube_layout = gpu
                .create_bind_group_layout(&layout(BindingKind::CubeTexture))
                .await?;
            gpu.create_bind_group(&cube_layout, &entries).await?;
            let flat_layout = gpu
                .create_bind_group_layout(&layout(BindingKind::Texture))
                .await?;
            assert!(gpu.create_bind_group(&flat_layout, &entries).await.is_err());
            let flat = [BindGroupEntry {
                binding: 0,
                resource: Binding::Texture(&cube),
            }];
            assert!(gpu.create_bind_group(&flat_layout, &flat).await.is_err());
            assert!(gpu.write_texture(&cube, &[0; 16]).await.is_err());
            Ok(())
        })
    }
}
