#[cfg(test)]
mod tests {
    use super::Restitution;

    #[test]
    fn restitution_accepts_only_finite_unit_interval_values() {
        for value in [0.0, 0.6, 1.0] {
            assert_eq!(Restitution::new(value).unwrap().get(), value);
        }
        for value in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -0.01, 1.01] {
            assert_eq!(Restitution::new(value), None);
        }
        assert_eq!(Restitution::default().get(), 0.0);
    }
}
/// A finite restitution coefficient in the inclusive range from zero to one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Restitution(f32);

impl Restitution {
    /// Creates a coefficient if the value is valid for the solver.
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
