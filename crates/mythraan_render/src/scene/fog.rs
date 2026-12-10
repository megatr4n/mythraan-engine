//! Frame parameters for Studio's distance fog.

const CLEAR_DISTANCE_M: f32 = 12.0;
const INV_HALF_DISTANCE: f32 = 1.0 / 20.0;

pub(super) fn uniform(enabled: bool) -> [f32; 4] {
    if enabled {
        [CLEAR_DISTANCE_M, INV_HALF_DISTANCE, 1.0, 0.0]
    } else {
        [0.0; 4]
    }
}

#[cfg(test)]
pub(super) fn reference(
    lit: mythraan_math::glam::Vec3,
    horizon: mythraan_math::glam::Vec3,
    eye: mythraan_math::glam::Vec3,
    position: mythraan_math::glam::Vec3,
    enabled: bool,
) -> mythraan_math::glam::Vec3 {
    if !enabled {
        return lit;
    }
    let distance_in_fog = (position.distance(eye) - CLEAR_DISTANCE_M).max(0.0);
    let transmittance = (-distance_in_fog * INV_HALF_DISTANCE).exp2();
    lit.lerp(horizon, 1.0 - transmittance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

    const LIT: Vec3 = Vec3::new(0.12, 0.42, 0.70);
    const HORIZON: Vec3 = Vec3::new(0.20, 0.23, 0.27);

    #[test]
    fn fog_reference_preserves_the_clear_range_and_reaches_the_horizon() {
        let color = |x, enabled| reference(LIT, HORIZON, Vec3::ZERO, Vec3::X * x, enabled);
        assert_eq!(color(52.0, false), LIT);
        for distance in [0.0, 6.0, 12.0] {
            assert_eq!(color(distance, true), LIT);
        }
        assert!(color(32.0, true).abs_diff_eq(LIT.lerp(HORIZON, 0.5), 1e-6));
        assert!(color(52.0, true).abs_diff_eq(LIT.lerp(HORIZON, 0.75), 1e-6));
        assert_eq!(color(1e30, true), HORIZON);
        let mut previous = LIT.distance(HORIZON);
        for distance in 13..=80 {
            let remaining = color(distance as f32, true).distance(HORIZON);
            assert!(remaining < previous);
            previous = remaining;
        }
    }

    #[test]
    fn fog_reference_depends_on_radial_distance_from_the_eye() {
        let eye = Vec3::new(7.0, -3.0, 12.0);
        let color = |offset| reference(LIT, HORIZON, eye, eye + offset, true);
        assert!(
            color(Vec3::new(0.0, 0.0, -40.0))
                .abs_diff_eq(color(Vec3::new(24.0, 0.0, -32.0)), 1e-6,)
        );
        assert_ne!(
            color(Vec3::new(0.0, 0.0, -32.0)),
            color(Vec3::new(24.0, 0.0, -32.0))
        );
    }
}
