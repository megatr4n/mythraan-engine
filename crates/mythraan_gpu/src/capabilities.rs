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

/// Support for a single-sampled Depth32Float directional shadow map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowCapabilities {
    /// Maximum square extent supporting a depth-only writer and a comparison reader.
    /// Zero indicates that a required usage or comparison sampling is unavailable.
    pub max_resolution: u32,
    /// The adapter also supports filtering the comparison results.
    pub linear_comparison: bool,
}

impl ShadowCapabilities {
    /// Whether the requested square map can be used by both passes.
    pub fn supports(self, resolution: u32) -> bool {
        resolution != 0 && resolution <= self.max_resolution
    }
}

#[cfg(test)]
mod shadow_tests {
    use super::ShadowCapabilities;

    #[test]
    fn nearest_shadow_support_is_independent_of_linear_filtering() {
        let caps = ShadowCapabilities {
            max_resolution: 2048,
            linear_comparison: false,
        };
        assert!(caps.supports(2048));
        assert!(!caps.supports(2049));
        assert!(!caps.supports(0));
        assert!(!ShadowCapabilities::default().supports(1));
    }
}
