use mythraan_math::{
    glam::{DMat3, Vec3Swizzles},
    transform::Transform,
};
use thiserror::Error;

use crate::{DropSimulation, FallError};

/// A box could not be placed in the floor simulation.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum BoxStartError {
    /// The transform cannot produce a valid rigid body.
    #[error("The selected object's transform cannot form a valid collider.")]
    InvalidPose,
    /// The rotated box already extends below the floor.
    #[error("The selected object intersects the floor. Raise it before starting simulation.")]
    BelowFloor,
}

/// A dynamic box with authored dimensions and orientation above the floor at Y = 0.
pub struct FallingBox(DropSimulation);

impl FallingBox {
    /// Checks whether a centered unit box transformed by this pose can start above the floor.
    ///
    /// # Errors
    ///
    /// Returns the reason an invalid transform or an initial floor overlap prevents startup.
    pub fn validate(transform: Transform) -> Result<(), BoxStartError> {
        let half = transform.scale * 0.5;
        if half.min_element() <= 0.0
            || !half.is_finite()
            || !transform.translation.is_finite()
            || !transform.rotation.is_normalized()
        {
            return Err(BoxStartError::InvalidPose);
        }

        // Check the unit-density mass and principal moments in the solver's precision.
        let mass = half.x * half.y * half.z * 8.0;
        let squared = half * half / 3.0;
        let inertia = (squared.yzx() + squared.zxy()) * mass;
        if !mass.is_normal() || !inertia.to_array().into_iter().all(f32::is_normal) {
            return Err(BoxStartError::InvalidPose);
        }

        let rotation = DMat3::from_quat(transform.rotation.as_dquat().normalize());
        let projected = rotation.x_axis.abs() * f64::from(half.x)
            + rotation.y_axis.abs() * f64::from(half.y)
            + rotation.z_axis.abs() * f64::from(half.z);
        let center = transform.translation.as_dvec3();
        if (center.abs() + projected).max_element() > f64::from(f32::MAX) {
            return Err(BoxStartError::InvalidPose);
        }

        // The authored coordinates and the solver pose use f32 even though the projection
        // uses f64. Allow rounding at contact, scaled to the magnitude of the two operands.
        let contact_slack = 4.0 * f64::from(f32::EPSILON) * center.y.abs().max(projected.y);
        if center.y - projected.y < -contact_slack {
            return Err(BoxStartError::BelowFloor);
        }
        Ok(())
    }

    /// Starts a fresh simulation at the authored transform with zero velocity.
    ///
    /// # Errors
    ///
    /// Returns the corresponding [`BoxStartError`] when the box cannot be placed.
    pub fn new(transform: Transform) -> Result<Self, BoxStartError> {
        Self::validate(transform)?;
        Ok(Self(DropSimulation::new(transform)))
    }

    /// Advances one fixed 60 Hz tick.
    pub fn step(&mut self) {
        self.0.step();
    }

    /// Samples the latest two simulated poses while keeping the authored scale.
    ///
    /// # Errors
    ///
    /// Returns [`FallError::InvalidPose`] after a backend failure or for a nonfinite blend.
    pub fn pose(&self, alpha: f32) -> Result<Transform, FallError> {
        self.0.pose(0, alpha)
    }
}
