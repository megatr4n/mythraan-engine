use crate::{DepthFormat, slots::Key};

use super::{Gpu, GpuError};

/// Identifies a depth attachment owned by this device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DepthTextureHandle(pub(super) Key);

impl DepthFormat {
    pub(super) fn backend(self) -> wgpu::TextureFormat {
        match self {
            Self::Depth32Float => wgpu::TextureFormat::Depth32Float,
        }
    }
}

impl Gpu {
    /// Reports the opened device's depth-map limits and optional comparison filtering.
    pub fn shadow_capabilities(&self) -> Result<crate::ShadowCapabilities, GpuError> {
        self.check_status()?;
        let features = self
            .adapter
            .get_texture_format_features(wgpu::TextureFormat::Depth32Float);
        let supported = features.allowed_usages.contains(
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        ) && self
            .adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::COMPARISON_SAMPLERS);
        Ok(crate::ShadowCapabilities {
            max_resolution: if supported {
                self.device.limits().max_texture_dimension_2d
            } else {
                0
            },
            linear_comparison: supported
                && features
                    .flags
                    .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE),
        })
    }

    /// Allocates a depth-only attachment at a nonzero physical extent.
    pub fn create_depth_texture(
        &mut self,
        [width, height]: [u32; 2],
        format: DepthFormat,
    ) -> Result<DepthTextureHandle, GpuError> {
        self.allocate_depth(
            [width, height],
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
            1,
        )
    }

    /// Allocates a four-sample camera depth attachment.
    pub fn create_depth_msaa4(
        &mut self,
        size: [u32; 2],
        format: DepthFormat,
    ) -> Result<DepthTextureHandle, GpuError> {
        self.allocate_depth(size, format, wgpu::TextureUsages::RENDER_ATTACHMENT, 4)
    }

    /// Creates a single-sampled depth map for a depth pass and subsequent shader reads.
    pub fn create_sampled_depth(
        &mut self,
        size: [u32; 2],
        format: DepthFormat,
    ) -> Result<DepthTextureHandle, GpuError> {
        self.allocate_depth(
            size,
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            1,
        )
    }

    fn allocate_depth(
        &mut self,
        [width, height]: [u32; 2],
        format: DepthFormat,
        usage: wgpu::TextureUsages,
        samples: u32,
    ) -> Result<DepthTextureHandle, GpuError> {
        self.check_status()?;
        let maximum = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > maximum || height > maximum {
            return Err(GpuError::InvalidDescriptor(
                "depth extent outside device limits",
            ));
        }
        let format = format.backend();
        let features = self.adapter.get_texture_format_features(format);
        if !features.allowed_usages.contains(usage) {
            return Err(GpuError::Unsupported("depth render attachment format"));
        }
        if samples == 4
            && !features
                .flags
                .contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
        {
            return Err(GpuError::Unsupported("4x MSAA camera depth format"));
        }
        let view = self
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Mythraan depth attachment"),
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
            })
            .create_view(&Default::default());
        self.check_handle_status()?;
        Ok(DepthTextureHandle(self.depths.insert(view)))
    }

    /// Invalidates the depth handle and releases the attachment after its fence.
    pub fn destroy_depth_texture(&mut self, handle: &DepthTextureHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "depth texture", |gpu| &mut gpu.depths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_test::adapter::block_on;

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn allocates_and_retires_depth_attachments() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let format = DepthFormat::Depth32Float;
            assert!(matches!(
                gpu.create_depth_texture([0, 12], format),
                Err(GpuError::InvalidDescriptor(_))
            ));
            let attachment = gpu.create_depth_texture([12, 16], format)?;
            let texture = gpu.depths.get(&attachment.0).unwrap().texture();
            assert_eq!([texture.width(), texture.height()], [12, 16]);
            assert_eq!(texture.format(), wgpu::TextureFormat::Depth32Float);
            gpu.destroy_depth_texture(&attachment)?;
            assert!(matches!(
                gpu.destroy_depth_texture(&attachment),
                Err(GpuError::InvalidHandle("depth texture"))
            ));
            Ok(())
        })
    }
}
