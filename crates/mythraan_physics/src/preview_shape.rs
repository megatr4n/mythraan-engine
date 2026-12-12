use mythraan_math::{glam::Vec3, transform::Transform};
use rapier3d::prelude::SharedShape;

use crate::{BoxMotion, BoxStartError, PreviewBodySettings};

#[cfg(test)]
mod capsule_tests {
    use super::*;
    use mythraan_math::glam::Quat;

    #[test]
    fn capsule_floor_clearance_follows_the_rotated_axis() {
        let capsule = PreviewGeometry::Capsule {
            half_segment: 0.45,
            radius: 0.3,
        };
        for (rotation, height) in [(Quat::IDENTITY, 0.75), (Quat::from_rotation_z(1.57), 0.301)] {
            let mut pose = Transform {
                translation: Vec3::Y * height,
                rotation,
                ..Transform::IDENTITY
            };
            assert_eq!(capsule.validate(pose, BoxMotion::Dynamic), Ok(()));
            pose.translation.y -= 0.002;
            assert_eq!(
                capsule.validate(pose, BoxMotion::Dynamic),
                Err(BoxStartError::BelowFloor)
            );
        }
    }

    #[test]
    fn capsule_rejects_invalid_dimensions_motion_and_pose() {
        let pose = Transform {
            translation: Vec3::Y,
            ..Transform::IDENTITY
        };
        for (half_segment, radius) in [
            (0.0, 0.3),
            (-0.45, 0.3),
            (f32::INFINITY, 0.3),
            (0.45, 0.0),
            (0.45, f32::NAN),
            (0.45, 1.0e-20),
            (1.0e20, 1.0e20),
        ] {
            let shape = PreviewGeometry::Capsule {
                half_segment,
                radius,
            };
            assert_eq!(
                shape.validate(pose, BoxMotion::Dynamic),
                Err(BoxStartError::InvalidPose)
            );
        }
        let capsule = PreviewGeometry::Capsule {
            half_segment: 0.45,
            radius: 0.3,
        };
        assert_eq!(
            capsule.validate(pose, BoxMotion::Static),
            Err(BoxStartError::InvalidPose)
        );
        for pose in [
            Transform {
                scale: Vec3::splat(2.0),
                ..pose
            },
            Transform {
                translation: Vec3::NAN,
                ..pose
            },
            Transform {
                rotation: Quat::NAN,
                ..pose
            },
        ] {
            assert_eq!(
                capsule.validate(pose, BoxMotion::Dynamic),
                Err(BoxStartError::InvalidPose)
            );
        }
    }
}

/// A body pose, motion, contact settings, and collider shape for the fixed preview.
pub type PreviewBody = (Transform, BoxMotion, PreviewBodySettings, PreviewShape);

/// Extensible collider geometry for the fixed physics preview.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewGeometry {
    /// A unit cube scaled by the authored pose.
    Cuboid,
    /// A centered ball with a radius in metres.
    Sphere(f32),
    /// A centered Y-axis capsule at unit scale.
    Capsule {
        /// Distance from the center to either cap center in metres.
        half_segment: f32,
        /// Radius of the cylinder and caps in metres.
        radius: f32,
    },
}

impl From<PreviewShape> for PreviewGeometry {
    fn from(shape: PreviewShape) -> Self {
        match shape {
            PreviewShape::Cuboid => Self::Cuboid,
            PreviewShape::Sphere(radius) => Self::Sphere(radius),
        }
    }
}

impl PreviewGeometry {
    /// Checks whether the geometry and initial placement can enter the preview.
    ///
    /// # Errors
    ///
    /// Reports invalid geometry or a dynamic body that penetrates the floor.
    pub fn validate(self, pose: Transform, motion: BoxMotion) -> Result<(), BoxStartError> {
        let (half_segment, radius) = match self {
            Self::Cuboid => return PreviewShape::Cuboid.validate(pose, motion),
            Self::Sphere(radius) => return PreviewShape::Sphere(radius).validate(pose, motion),
            Self::Capsule {
                half_segment,
                radius,
            } => (half_segment, radius),
        };
        if !half_segment.is_finite()
            || half_segment <= 0.0
            || !radius.is_finite()
            || radius <= 0.0
            || motion != BoxMotion::Dynamic
            || pose.scale != Vec3::ONE
            || !pose.rotation.is_normalized()
            || !(pose.translation.abs() + (half_segment + radius)).is_finite()
        {
            return Err(BoxStartError::InvalidPose);
        }
        let properties = SharedShape::capsule_y(half_segment, radius).mass_properties(1.0);
        if !properties.mass().is_normal()
            || !properties
                .principal_inertia()
                .to_array()
                .into_iter()
                .all(f32::is_normal)
            || !properties
                .inv_principal_inertia
                .to_array()
                .into_iter()
                .all(f32::is_normal)
        {
            return Err(BoxStartError::InvalidPose);
        }
        let down = half_segment * (pose.rotation * Vec3::Y).y.abs() + radius;
        if pose.translation.y < down {
            return Err(BoxStartError::BelowFloor);
        }
        Ok(())
    }
}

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
