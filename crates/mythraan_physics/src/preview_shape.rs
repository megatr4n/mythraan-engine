use mythraan_math::{glam::Vec3, transform::Transform};

use crate::{BoxMotion, BoxStartError, PreviewBodySettings};

/// A body pose, motion, contact settings, and collider shape for the fixed preview.
pub type PreviewBody = (Transform, BoxMotion, PreviewBodySettings, PreviewShape);

/// Collider geometry in the fixed physics preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewShape {
    /// A unit cube scaled by the authored transform.
    Cuboid,
    /// A centered ball with a radius in metres. Requires a unit-scale Dynamic pose.
    Sphere(f32),
}

impl PreviewShape {
    /// Validates the geometry and initial placement for the requested motion.
    ///
    /// # Errors
    ///
    /// An invalid pose, size, or floor penetration prevents the preview from starting.
    pub fn validate(self, pose: Transform, motion: BoxMotion) -> Result<(), BoxStartError> {
        let Self::Sphere(radius) = self else {
            return motion.validate(pose);
        };
        let mass = (4.0 * std::f32::consts::PI / 3.0) * radius.powi(3);
        let inertia = (0.4 * mass) * radius.powi(2);
        if motion != BoxMotion::Dynamic
            || pose.scale != Vec3::ONE
            || !pose.rotation.is_normalized()
            || !radius.is_sign_positive()
            || !mass.is_normal()
            || !inertia.is_normal()
            || !inertia.recip().is_normal()
            || !(pose.translation.abs() + radius).is_finite()
        {
            return Err(BoxStartError::InvalidPose);
        }
        if pose.translation.y < radius {
            return Err(BoxStartError::BelowFloor);
        }
        Ok(())
    }
}
