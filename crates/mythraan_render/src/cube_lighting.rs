use mythraan_math::glam::Vec3;

pub(crate) const BASE: [f32; 4] = [0.42, 0.42, 0.42, 1.0];
const AMBIENT: f32 = 0.20;
const LIGHT_RGB: [f32; 3] = [1.0, 0.95, 0.88];
const INTENSITY: f32 = 0.85;

pub(crate) fn light_uniforms() -> [[f32; 4]; 2] {
    let [x, y, z] = Vec3::new(-3.0, 5.0, 4.0).normalize().to_array();
    let [r, g, b] = LIGHT_RGB;
    [[x, y, z, AMBIENT], [r, g, b, INTENSITY]]
}

#[cfg(test)]
pub(crate) fn lambert(
    base: Vec3,
    normal: Vec3,
    direction: Vec3,
    light: Vec3,
    ambient: f32,
    intensity: f32,
) -> Vec3 {
    let incidence = normal.dot(direction).max(0.0);
    base * (Vec3::splat(ambient) + light * (intensity * incidence))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lambert_has_full_diffuse_head_on_and_ambient_off_axis() {
        for (normal, expected) in [(Vec3::Y, 0.5), (Vec3::X, 0.1), (Vec3::NEG_Y, 0.1)] {
            let actual = lambert(Vec3::splat(0.5), normal, Vec3::Y, Vec3::ONE, 0.2, 0.8);
            assert!(actual.abs_diff_eq(Vec3::splat(expected), 1.0e-6));
        }
    }
}
