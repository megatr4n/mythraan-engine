#![forbid(unsafe_code)]

//! Fixed-step physics for Mythraan.

use mythraan_app::Time;
use mythraan_math::{glam::Vec3, transform::Transform};
use rapier3d::prelude::{
    ColliderBuilder, IntegrationParameters, PhysicsWorld, Pose, RigidBodyBuilder, RigidBodyHandle,
    SharedShape,
};
use thiserror::Error;

mod box_drop;
mod fixed;

#[cfg(test)]
mod box_tests;

pub use box_drop::{BoxStartError, FallingBox};
pub use fixed::PhysicsPlugin;

#[cfg(test)]
mod tests;

/// A dropped cube could not be started or simulated.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum FallError {
    /// The authored cube is unsupported or intersects the floor.
    #[error("Select an upright, uniformly scaled cube on or above the floor.")]
    InvalidStart,
    /// The backend could not produce a finite pose.
    #[error("The physics solver could not produce a cube pose.")]
    InvalidPose,
}

/// A dynamic cube above a static floor whose top is at Y = 0.
pub struct FallingCube(DropSimulation);

impl FallingCube {
    /// Returns whether this transform describes a supported cube and starting height.
    #[must_use]
    pub fn supports(transform: Transform) -> bool {
        let side = transform.scale.x;
        let half = side * 0.5;
        // The cube's inertia scales with the fifth power of its side at unit density.
        side > 0.0
            && side.powi(5).is_normal()
            && transform.scale == Vec3::splat(side)
            && transform.translation.is_finite()
            && transform.translation.y >= half
            && (transform.translation.abs() + Vec3::splat(half)).is_finite()
            && transform.rotation.is_normalized()
            && (transform.rotation * Vec3::Y).abs_diff_eq(Vec3::Y, 1e-6)
    }

    /// Starts a fresh simulation at the authored pose with zero velocity.
    ///
    /// # Errors
    ///
    /// Returns [`FallError::InvalidStart`] for unsupported or penetrating cubes.
    pub fn new(transform: Transform) -> Result<Self, FallError> {
        if !Self::supports(transform) {
            return Err(FallError::InvalidStart);
        }
        Ok(Self(DropSimulation::new(transform)))
    }

    /// Advances one 60 Hz tick. A backend failure remains available through [`Self::pose`].
    pub fn step(&mut self) {
        self.0.step();
    }

    /// Samples the last two fixed poses for rendering without changing the simulation.
    ///
    /// # Errors
    ///
    /// Returns [`FallError::InvalidPose`] after a backend failure or for a nonfinite blend.
    pub fn pose(&self, alpha: f32) -> Result<Transform, FallError> {
        self.0.pose(alpha)
    }
}

struct DropSimulation {
    world: PhysicsWorld,
    body: RigidBodyHandle,
    previous: Transform,
    current: Result<Transform, FallError>,
}

impl DropSimulation {
    fn new(transform: Transform) -> Self {
        let half = transform.scale * 0.5;
        let mut world = PhysicsWorld {
            gravity: Vec3::NEG_Y * 9.81,
            integration_parameters: IntegrationParameters {
                dt: Time::FIXED_STEP.as_secs_f32(),
                ..IntegrationParameters::default()
            },
            ..PhysicsWorld::default()
        };
        world.insert_collider(ColliderBuilder::new(SharedShape::halfspace(Vec3::Y)), None);
        let (body, _) = world.insert(
            RigidBodyBuilder::dynamic()
                .pose(Pose::from_parts(transform.translation, transform.rotation)),
            ColliderBuilder::cuboid(half.x, half.y, half.z).restitution(0.0),
        );
        Self {
            world,
            body,
            previous: transform,
            current: Ok(transform),
        }
    }

    fn step(&mut self) {
        let Ok(previous) = self.current else {
            return;
        };
        self.world.step();
        self.previous = previous;
        self.current = self
            .world
            .bodies
            .get(self.body)
            .and_then(|body| {
                let translation = body.translation();
                let rotation = *body.rotation();
                (self.world.quarantine().is_empty()
                    && translation.is_finite()
                    && rotation.is_normalized())
                .then_some(Transform {
                    translation,
                    rotation,
                    ..previous
                })
            })
            .ok_or(FallError::InvalidPose);
    }

    fn pose(&self, alpha: f32) -> Result<Transform, FallError> {
        let current = self.current?;
        if !alpha.is_finite() {
            return Err(FallError::InvalidPose);
        }
        if alpha >= 1.0 || self.previous == current {
            return Ok(current);
        }
        if alpha <= 0.0 {
            return Ok(self.previous);
        }
        Ok(Transform {
            translation: self.previous.translation.lerp(current.translation, alpha),
            rotation: self.previous.rotation.slerp(current.rotation, alpha),
            scale: current.scale,
        })
    }
}
