use gltf::json::{
    texture::{MagFilter, MinFilter, Sampler, WrappingMode},
    validation::Checked,
};

/// Addressing mode for one axis of a glTF texture.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextureWrap {
    /// Repeat the image.
    #[default]
    Repeat,
    /// Mirror the image on alternating repeats.
    MirroredRepeat,
    /// Clamp to the closest edge.
    ClampToEdge,
}

/// Filtering between texels in a single mip level.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextureFilter {
    /// Select the nearest texel.
    Nearest,
    /// Interpolate between neighboring texels.
    #[default]
    Linear,
}

/// Sampler settings for one glTF texture using a single mip level.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TextureSampler {
    /// Addressing for U and V, in that order.
    pub wrap: [TextureWrap; 2],
    /// Minification of the base level, using glTF's non-mipmapped fallback.
    pub min_filter: TextureFilter,
    /// Magnification of the base level.
    pub mag_filter: TextureFilter,
}

impl TextureSampler {
    pub(super) fn from_gltf(source: &Sampler) -> Self {
        // The document validator has already rejected invalid enum values.
        let wrap = |mode| match mode {
            Checked::Valid(WrappingMode::ClampToEdge) => TextureWrap::ClampToEdge,
            Checked::Valid(WrappingMode::MirroredRepeat) => TextureWrap::MirroredRepeat,
            _ => TextureWrap::Repeat,
        };
        let min_filter = match source.min_filter {
            Some(Checked::Valid(
                MinFilter::Nearest
                | MinFilter::NearestMipmapNearest
                | MinFilter::NearestMipmapLinear,
            )) => TextureFilter::Nearest,
            _ => TextureFilter::Linear,
        };
        let mag_filter = match source.mag_filter {
            Some(Checked::Valid(MagFilter::Nearest)) => TextureFilter::Nearest,
            _ => TextureFilter::Linear,
        };
        Self {
            wrap: [wrap(source.wrap_s), wrap(source.wrap_t)],
            min_filter,
            mag_filter,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_single_level_fallback_to_each_gltf_minification_mode() {
        use MinFilter::*;

        for (min, expected) in [
            (Nearest, TextureFilter::Nearest),
            (NearestMipmapNearest, TextureFilter::Nearest),
            (NearestMipmapLinear, TextureFilter::Nearest),
            (Linear, TextureFilter::Linear),
            (LinearMipmapNearest, TextureFilter::Linear),
            (LinearMipmapLinear, TextureFilter::Linear),
        ] {
            let source = Sampler {
                min_filter: Some(Checked::Valid(min)),
                ..Sampler::default()
            };
            assert_eq!(TextureSampler::from_gltf(&source).min_filter, expected);
        }
    }

    #[test]
    fn defaults_to_repeat_and_linear_with_independent_axis_overrides() {
        assert_eq!(
            TextureSampler::from_gltf(&Sampler::default()),
            TextureSampler {
                wrap: [TextureWrap::Repeat; 2],
                min_filter: TextureFilter::Linear,
                mag_filter: TextureFilter::Linear,
            }
        );
        let source = Sampler {
            mag_filter: Some(Checked::Valid(MagFilter::Nearest)),
            wrap_s: Checked::Valid(WrappingMode::ClampToEdge),
            wrap_t: Checked::Valid(WrappingMode::MirroredRepeat),
            ..Sampler::default()
        };
        assert_eq!(
            TextureSampler::from_gltf(&source),
            TextureSampler {
                wrap: [TextureWrap::ClampToEdge, TextureWrap::MirroredRepeat],
                min_filter: TextureFilter::Linear,
                mag_filter: TextureFilter::Nearest,
            }
        );
    }
}
