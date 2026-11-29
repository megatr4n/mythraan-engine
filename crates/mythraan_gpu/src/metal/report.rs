use super::{Gpu, GpuError, Surface};

impl Gpu {
    /// Reports the selected adapter and the renderer-visible features of this device.
    ///
    /// A supplied surface adds its preferred color format and supported presentation modes.
    /// This is startup diagnostic output. Its text format is intended for benchmark logs.
    pub fn adapter_report(&self, surface: Option<&Surface>) -> Result<String, GpuError> {
        let caps = self.capabilities()?;
        let adapter = self.adapter.get_info();
        let kind = match adapter.device_type {
            wgpu::DeviceType::IntegratedGpu => "integrated",
            wgpu::DeviceType::DiscreteGpu => "discrete",
            wgpu::DeviceType::VirtualGpu => "virtual",
            wgpu::DeviceType::Cpu => "cpu",
            wgpu::DeviceType::Other => "other",
        };
        let max_extent = self.device.limits().max_texture_dimension_2d;
        let mut report = format!(
            "adapter={:?} backend=Metal kind={kind} compute={} indirect_draw={} max_texture_2d={max_extent}",
            adapter.name, caps.compute, caps.indirect_draw,
        );
        if let Some(surface) = surface {
            use std::fmt::Write;
            let format = self.surface_color_format(surface)?;
            let modes = surface.inner.get_capabilities(&self.adapter).present_modes;
            write!(
                report,
                " surface_format={format:?} vsync_supported={} immediate_supported={}",
                modes.contains(&wgpu::PresentMode::Fifo),
                modes.contains(&wgpu::PresentMode::Immediate),
            )
            .map_err(|_| GpuError::InvalidDescriptor("could not format adapter report"))?;
        }
        Ok(report)
    }
}
