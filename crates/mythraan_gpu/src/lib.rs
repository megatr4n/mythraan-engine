#![forbid(unsafe_code)]

//! GPU capabilities and backend-independent rendering choices.

#[cfg(feature = "metal")]
mod metal;
#[cfg(feature = "metal")]
pub use metal::{FrameStatus, Gpu, GpuError, PresentMode, Surface, WindowHandle};

/// Rendering capabilities reported by the selected adapter.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    /// Supports compute shader dispatches.
    pub compute: bool,
    /// Supports indirect draws.
    pub indirect_draw: bool,
}

/// Rendering paths that can be evaluated on the current hardware.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QualityTier {
    /// Vertex and index draws with CPU-side visibility.
    Tier0,
    /// Compute visibility followed by indirect draws.
    Tier1,
}

impl Capabilities {
    /// Selects tier 1 when the adapter supports it and measurements favor it.
    pub fn quality_tier(self, measured_faster: bool) -> QualityTier {
        if self.compute && self.indirect_draw && measured_faster {
            QualityTier::Tier1
        } else {
            QualityTier::Tier0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Capabilities, QualityTier};

    #[test]
    fn compute_and_indirect_need_a_measured_win() {
        for compute in [false, true] {
            for indirect_draw in [false, true] {
                let capabilities = Capabilities {
                    compute,
                    indirect_draw,
                };
                assert_eq!(capabilities.quality_tier(false), QualityTier::Tier0);
                let expected = if compute && indirect_draw {
                    QualityTier::Tier1
                } else {
                    QualityTier::Tier0
                };
                assert_eq!(capabilities.quality_tier(true), expected);
            }
        }
    }
}
