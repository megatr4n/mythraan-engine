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
mod group_drop;

#[cfg(test)]
mod box_tests;

#[cfg(test)]
mod group_tests;

pub use box_drop::{BoxStartError, FallingBox};
pub use fixed::PhysicsPlugin;
pub use group_drop::{BoxGroupError, BoxMotion, BoxPreviewError, FallingBoxes};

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
        self.0.pose(0, alpha)
    }
}

struct DropSimulation {
    world: PhysicsWorld,
    bodies: Vec<Option<DropBody>>,
    failed: bool,
}

struct DropBody {
    handle: RigidBodyHandle,
    previous: Transform,
    current: Transform,
}

impl DropSimulation {
    fn new(transform: Transform) -> Self {
        Self::with_bodies([(transform, BoxMotion::Dynamic)])
    }

    fn with_bodies(inputs: impl IntoIterator<Item = (Transform, BoxMotion)>) -> Self {
        let mut world = PhysicsWorld {
            gravity: Vec3::NEG_Y * 9.81,
            integration_parameters: IntegrationParameters {
                dt: Time::FIXED_STEP.as_secs_f32(),
                ..IntegrationParameters::default()
            },
            ..PhysicsWorld::default()
        };
        world.insert_collider(ColliderBuilder::new(SharedShape::halfspace(Vec3::Y)), None);
        let bodies = inputs
            .into_iter()
            .map(|(transform, motion)| {
                let half = transform.scale * 0.5;
                let pose = Pose::from_parts(transform.translation, transform.rotation);
                let collider = ColliderBuilder::cuboid(half.x, half.y, half.z).restitution(0.0);
                if motion == BoxMotion::Static {
                    world.insert_collider(collider.position(pose), None);
                    return None;
                }
                let (handle, _) = world.insert(RigidBodyBuilder::dynamic().pose(pose), collider);
                Some(DropBody {
                    handle,
                    previous: transform,
                    current: transform,
                })
            })
            .collect();
        Self {
            world,
            bodies,
            failed: false,
        }
    }

    fn step(&mut self) {
        if self.failed {
            return;
        }
        self.world.step();
        self.failed = !self.world.quarantine().is_empty();
        for body in self.bodies.iter_mut().flatten() {
            let Some(simulated) = self.world.bodies.get(body.handle) else {
                self.failed = true;
                break;
            };
            let translation = simulated.translation();
            let rotation = *simulated.rotation();
            if !translation.is_finite() || !rotation.is_normalized() {
                self.failed = true;
                break;
            }
            body.previous = body.current;
            body.current.translation = translation;
            body.current.rotation = rotation;
        }
    }

    fn pose(&self, index: usize, alpha: f32) -> Result<Transform, FallError> {
        if self.failed || !alpha.is_finite() {
            return Err(FallError::InvalidPose);
        }
        let body = self
            .bodies
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(FallError::InvalidPose)?;
        let current = body.current;
        let previous = body.previous;
        if alpha >= 1.0 || previous == current {
            return Ok(current);
        }
        if alpha <= 0.0 {
            return Ok(previous);
        }
        let translation = previous.translation.lerp(current.translation, alpha);
        let rotation = previous.rotation.slerp(current.rotation, alpha);
        if !translation.is_finite() || !rotation.is_normalized() {
            return Err(FallError::InvalidPose);
        }
        Ok(Transform {
            translation,
            rotation,
            scale: current.scale,
        })
    }
}
