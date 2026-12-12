#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::{
        glam::{Quat, Vec3},
        transform::Transform,
    };
    use mythraan_physics::{BoxMotion, BoxStartError};

    #[test]
    fn capsule_dimensions_validate_the_whole_pair() {
        assert_eq!(
            StudioCapsuleSize::default(),
            StudioCapsuleSize::new(0.30, 1.50).unwrap()
        );
        for (radius, height) in [
            (-0.1, 1.2),
            (0.049, 1.2),
            (2.01, 6.0),
            (0.25, 6.01),
            (0.45, 0.90),
            (0.45, 0.919),
            (f32::NAN, 1.2),
            (0.25, f32::INFINITY),
        ] {
            assert!(
                StudioCapsuleSize::new(radius, height).is_none(),
                "{radius}, {height}"
            );
        }
        assert!(StudioCapsuleSize::new(0.45, 0.92).is_some());
        assert!(StudioCapsuleSize::new(0.05, 0.12).is_some());
        assert!(StudioCapsuleSize::new(2.0, 6.0).is_some());
    }

    #[test]
    fn capsule_size_controls_tilted_clearance_and_bounds() {
        let small = StudioCapsuleSize::new(0.25, 1.2).unwrap();
        let large = StudioCapsuleSize::new(0.45, 1.6).unwrap();
        assert!((small.half_segment() - 0.35).abs() < 1.0e-6);
        assert!((large.half_segment() - 0.35).abs() < 1.0e-6);
        assert_eq!(large.half_extents(), Vec3::new(0.45, 0.80, 0.45));
        let pose = Transform {
            translation: Vec3::Y * 0.51,
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_4),
            ..Transform::IDENTITY
        };
        assert_eq!(small.geometry().validate(pose, BoxMotion::Dynamic), Ok(()));
        assert_eq!(
            large.geometry().validate(pose, BoxMotion::Dynamic),
            Err(BoxStartError::BelowFloor)
        );
    }
}
use mythraan_ecs::{Entity, World};
use mythraan_math::glam::Vec3;
use mythraan_physics::PreviewGeometry;

use crate::StudioCapsule;

/// Validated preview dimensions of a centered capsule, in metres.
///
/// Studio retains them through Stop for the live entity. Loading a document
/// or restoring a deleted capsule uses the built-in dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StudioCapsuleSize {
    radius: f32,
    height: f32,
}

impl Default for StudioCapsuleSize {
    fn default() -> Self {
        Self {
            radius: StudioCapsule::RADIUS,
            height: 2.0 * (StudioCapsule::HALF_SEGMENT + StudioCapsule::RADIUS),
        }
    }
}

impl StudioCapsuleSize {
    /// Validates a radius and the full tip-to-tip height together.
    ///
    /// The radius is 0.05 to 2.00 m, the height is at most 6.00 m, and the
    /// cylinder between caps must be at least 0.02 m long.
    #[must_use]
    pub fn new(radius: f32, height: f32) -> Option<Self> {
        // Allow one representable step for decimal input at the minimum.
        let minimum = (2.0 * radius + 0.02).next_down();
        ((0.05..=2.0).contains(&radius) && (minimum..=6.0).contains(&height))
            .then_some(Self { radius, height })
    }

    /// Returns the current dimensions of a live capsule.
    #[must_use]
    pub fn for_entity(world: &World, entity: Entity) -> Option<Self> {
        world.get::<StudioCapsule>(entity)?;
        Some(world.get::<Self>(entity).copied().unwrap_or_default())
    }

    /// Radius of each hemispherical cap.
    #[must_use]
    pub const fn radius(self) -> f32 {
        self.radius
    }

    /// Full tip-to-tip height.
    #[must_use]
    pub const fn height(self) -> f32 {
        self.height
    }

    /// Distance from the center to either cap center.
    #[must_use]
    pub const fn half_segment(self) -> f32 {
        self.height * 0.5 - self.radius
    }

    /// Half extents of the local axis-aligned bounds.
    #[must_use]
    pub fn half_extents(self) -> Vec3 {
        Vec3::new(self.radius, self.height * 0.5, self.radius)
    }

    pub(crate) fn geometry(self) -> PreviewGeometry {
        PreviewGeometry::Capsule {
            half_segment: self.half_segment(),
            radius: self.radius,
        }
    }
}
