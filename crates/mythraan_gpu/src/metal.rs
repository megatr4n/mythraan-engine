use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::Capabilities;

/// An owned window that can supply safe native handles.
pub trait WindowHandle: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static {}

impl<T: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static> WindowHandle for T {}

/// Failure to initialize or use the GPU.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    /// The Metal adapter could not be selected.
    #[error("no compatible Metal adapter: {0}")]
    NoAdapter(String),
    /// The window surface could not be created.
    #[error("could not create the window surface: {0}")]
    Surface(String),
}

/// A window surface owned independently of its window event loop.
pub struct Surface {
    inner: wgpu::Surface<'static>,
}

/// A selected adapter and its GPU backend.
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
}

impl Gpu {
    /// Selects a Metal adapter compatible with the supplied window.
    pub async fn open(window: Arc<impl WindowHandle>) -> Result<(Self, Surface), GpuError> {
        if !wgpu::Instance::enabled_backend_features().contains(wgpu::Backends::METAL) {
            return Err(GpuError::NoAdapter(
                "Metal is unavailable on this build".into(),
            ));
        }
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::METAL;
        let instance = wgpu::Instance::new(descriptor);
        let surface = Self::surface(&instance, window)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface.inner),
                ..Default::default()
            })
            .await
            .map_err(|error| GpuError::NoAdapter(error.to_string()))?;
        Ok((Self { instance, adapter }, surface))
    }

    /// Returns the capabilities of the selected adapter.
    pub fn capabilities(&self) -> Capabilities {
        let flags = self.adapter.get_downlevel_capabilities().flags;
        Capabilities {
            compute: flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS),
            indirect_draw: flags.contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION),
        }
    }

    /// Creates a new surface for an existing window and adapter.
    pub fn create_surface(&self, window: Arc<impl WindowHandle>) -> Result<Surface, GpuError> {
        Self::surface(&self.instance, window)
    }

    fn surface(
        instance: &wgpu::Instance,
        window: Arc<impl WindowHandle>,
    ) -> Result<Surface, GpuError> {
        instance
            .create_surface(window)
            .map(|inner| Surface { inner })
            .map_err(|error| GpuError::Surface(error.to_string()))
    }
}
