/// A finite friction coefficient in the inclusive range from zero to one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Friction(f32);

impl Default for Friction {
    fn default() -> Self {
        Self(0.5)
    }
}

impl Friction {
    /// Creates a coefficient if the value is valid for the preview.
    #[must_use]
    pub fn new(value: f32) -> Option<Self> {
        (0.0..=1.0).contains(&value).then_some(Self(value))
    }

    /// Returns the validated coefficient.
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::Friction;

    #[test]
    fn friction_accepts_only_finite_unit_interval_values() {
        for value in [0.0, 0.8, 1.0] {
            assert_eq!(Friction::new(value).unwrap().get(), value);
        }
        for value in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -0.01, 1.01] {
            assert_eq!(Friction::new(value), None);
        }
        assert_eq!(Friction::default().get(), 0.5);
    }
}
