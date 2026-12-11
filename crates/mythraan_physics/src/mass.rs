/// A validated explicit mass in kilograms for a dynamic preview prop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewMass(f32);

impl PreviewMass {
    /// The smallest explicit preview mass in kilograms.
    pub const MIN_KG: f32 = 0.1;
    /// The largest explicit preview mass in kilograms.
    pub const MAX_KG: f32 = 100.0;

    /// Creates a mass when it is finite and within the supported range.
    #[must_use]
    pub fn new(kilograms: f32) -> Option<Self> {
        (Self::MIN_KG..=Self::MAX_KG)
            .contains(&kilograms)
            .then_some(Self(kilograms))
    }

    /// Returns the mass in kilograms.
    #[must_use]
    pub const fn kilograms(self) -> f32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::PreviewMass;

    #[test]
    fn accepts_only_finite_preview_masses_in_range() {
        for value in [0.1, 0.125, 2.0, 100.0] {
            assert_eq!(PreviewMass::new(value).unwrap().kilograms(), value);
        }
        for value in [
            0.0,
            -1.0,
            0.09,
            100.01,
            f32::NAN,
            f32::NEG_INFINITY,
            f32::INFINITY,
        ] {
            assert_eq!(PreviewMass::new(value), None, "{value}");
        }
    }
}
