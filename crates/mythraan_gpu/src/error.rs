use std::fmt;

/// Controls whether presentation waits for the display refresh.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PresentMode {
    /// Synchronize to the display refresh.
    #[default]
    Vsync,
    /// Present immediately for performance measurement.
    Immediate,
}

/// Failure to initialize or use the GPU.
#[derive(thiserror::Error)]
pub enum GpuError {
    /// The Metal adapter could not be selected.
    #[error("no compatible Metal adapter: {0}")]
    NoAdapter(String),
    /// The adapter could not open a device and queue.
    #[error("could not open the GPU device: {0}")]
    Device(String),
    /// The GPU backend reported a validation, allocation or internal error.
    #[error("GPU backend error: {0}")]
    Backend(String),
    /// The device was lost and its resources must be recreated.
    #[error("the GPU device was lost")]
    DeviceLost,
    /// The window surface could not be created.
    #[error("could not create the window surface: {0}")]
    Surface(String),
    /// The size is outside the device's supported range.
    #[error("invalid surface extent {0}x{1} (device maximum {2})")]
    SurfaceExtent(u32, u32, u32),
    /// The selected presentation mode is unavailable.
    #[error("the surface does not support {0:?} presentation")]
    PresentMode(PresentMode),
    /// The resource descriptor is invalid for this device.
    #[error("invalid GPU descriptor: {0}")]
    InvalidDescriptor(&'static str),
    /// A required capability is unavailable.
    #[error("unsupported GPU capability: {0}")]
    Unsupported(&'static str),
    /// The handle is stale or belongs to a different device.
    #[error("invalid GPU {0} handle")]
    InvalidHandle(&'static str),
    /// A live pipeline still needs the resource.
    #[error("GPU {0} is still referenced by a pipeline")]
    ResourceInUse(&'static str),
    /// The device's submission sequence was exhausted.
    #[error("GPU submission sequence exhausted")]
    SubmissionExhausted,
    /// Waiting for a GPU submission failed.
    #[error("could not wait for GPU submission completion: {0}")]
    Completion(String),
    /// The surface has no current configuration.
    #[error("configure the window surface before drawing")]
    UnconfiguredSurface,
    /// The surface rejected frame acquisition.
    #[error("the surface rejected frame acquisition")]
    Acquire,
}

impl fmt::Debug for GpuError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // These messages come from the backend. Display retains the diagnostic.
            Self::NoAdapter(_) => formatter.debug_tuple("NoAdapter").finish_non_exhaustive(),
            Self::Device(_) => formatter.debug_tuple("Device").finish_non_exhaustive(),
            Self::Backend(_) => formatter.debug_tuple("Backend").finish_non_exhaustive(),
            Self::Surface(_) => formatter.debug_tuple("Surface").finish_non_exhaustive(),
            Self::Completion(_) => formatter.debug_tuple("Completion").finish_non_exhaustive(),
            Self::DeviceLost => formatter.write_str("DeviceLost"),
            Self::SurfaceExtent(width, height, maximum) => formatter
                .debug_tuple("SurfaceExtent")
                .field(width)
                .field(height)
                .field(maximum)
                .finish(),
            Self::PresentMode(mode) => formatter.debug_tuple("PresentMode").field(mode).finish(),
            Self::InvalidDescriptor(kind) => formatter
                .debug_tuple("InvalidDescriptor")
                .field(kind)
                .finish(),
            Self::Unsupported(capability) => formatter
                .debug_tuple("Unsupported")
                .field(capability)
                .finish(),
            Self::InvalidHandle(kind) => {
                formatter.debug_tuple("InvalidHandle").field(kind).finish()
            }
            Self::ResourceInUse(kind) => {
                formatter.debug_tuple("ResourceInUse").field(kind).finish()
            }
            Self::SubmissionExhausted => formatter.write_str("SubmissionExhausted"),
            Self::UnconfiguredSurface => formatter.write_str("UnconfiguredSurface"),
            Self::Acquire => formatter.write_str("Acquire"),
        }
    }
}

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn debug_keeps_backend_details_out_of_public_errors() {
        let detail = "FeaturesWGPU(VERTEX_WRITABLE_STORAGE), FeaturesWebGPU(...)";
        for (variant, error) in [
            ("Backend", GpuError::Backend(detail.into())),
            ("NoAdapter", GpuError::NoAdapter(detail.into())),
            ("Device", GpuError::Device(detail.into())),
            ("Surface", GpuError::Surface(detail.into())),
            ("Completion", GpuError::Completion(detail.into())),
        ] {
            let debug = format!("{error:?}");
            assert!(debug.starts_with(variant));
            assert!(!debug.contains("FeaturesWGPU"), "{debug}");
            assert!(!debug.contains("FeaturesWebGPU"), "{debug}");
            assert!(error.to_string().contains(detail));
        }
        assert_eq!(
            format!(
                "{:?}",
                GpuError::Unsupported("graphics read/write storage bindings")
            ),
            "Unsupported(\"graphics read/write storage bindings\")"
        );
    }
}
