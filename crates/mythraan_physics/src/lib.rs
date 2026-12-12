#![forbid(unsafe_code)]

//! Fixed-step physics for Mythraan.

use mythraan_app::Time;
use mythraan_math::{glam::Vec3, transform::Transform};
use rapier3d::prelude::{
    CoefficientCombineRule, ColliderBuilder, IntegrationParameters, PhysicsWorld, Pose,
    RigidBodyBuilder, RigidBodyHandle, SharedShape,
};
use thiserror::Error;

mod box_drop;
mod fixed;
mod friction;
mod group_drop;
mod mass;
mod preview_shape;
mod restitution;

#[cfg(test)]
mod box_tests;

#[cfg(test)]
mod group_tests;

pub use box_drop::{BoxStartError, FallingBox};
pub use fixed::PhysicsPlugin;
pub use friction::Friction;
pub use group_drop::{
    BoxGroupError, BoxMotion, BoxPreviewError, FallingBoxes, PreviewBodySettings, PreviewCuboid,
    PreviewSurface,
};
pub use mass::PreviewMass;
pub use preview_shape::{PreviewBody, PreviewGeometry, PreviewShape};
pub use restitution::Restitution;

/// A pose, motion, contact settings, and geometry for the fixed preview.
pub type PreviewGeometryBody = (Transform, BoxMotion, PreviewBodySettings, PreviewGeometry);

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

impl PreviewGeometry {
    fn backend_shape(self, scale: Vec3) -> SharedShape {
        match self {
            Self::Cuboid => {
                let half = scale * 0.5;
                SharedShape::cuboid(half.x, half.y, half.z)
            }
            Self::Sphere(radius) => SharedShape::ball(radius),
            Self::Capsule {
                half_segment,
                radius,
            } => SharedShape::capsule_y(half_segment, radius),
        }
    }
}

struct DropSimulation {
    world: PhysicsWorld,
    bodies: Vec<Option<DropBody>>,
    lift: Option<Lift>,
    failed: bool,
}

struct Lift {
    handle: RigidBodyHandle,
    start: Pose,
    tick: u16,
}

const LIFT_WAIT: u16 = 120;
const LIFT_RISE: u16 = 120;

fn lift_offset(tick: u16) -> f32 {
    let progress = f32::from(tick.saturating_sub(LIFT_WAIT).min(LIFT_RISE)) / f32::from(LIFT_RISE);
    progress * progress * (3.0 - 2.0 * progress)
}

struct DropBody {
    handle: RigidBodyHandle,
    previous: Transform,
    current: Transform,
}

impl DropSimulation {
    fn new(transform: Transform) -> Self {
        Self::with_platform(
            [(
                transform,
                BoxMotion::Dynamic,
                PreviewBodySettings::default(),
                PreviewGeometry::Cuboid,
            )],
            None,
        )
    }

    fn with_platform(
        inputs: impl IntoIterator<Item = PreviewGeometryBody>,
        lift_index: Option<usize>,
    ) -> Self {
        let mut world = PhysicsWorld {
            gravity: Vec3::NEG_Y * 9.81,
            integration_parameters: IntegrationParameters {
                dt: Time::FIXED_STEP.as_secs_f32(),
                ..IntegrationParameters::default()
            },
            ..PhysicsWorld::default()
        };
        world.insert_collider(
            ColliderBuilder::new(SharedShape::halfspace(Vec3::Y))
                .restitution_combine_rule(CoefficientCombineRule::Max),
            None,
        );
        let mut lift = None;
        let bodies = inputs
            .into_iter()
            .enumerate()
            .map(|(index, (transform, motion, settings, shape))| {
                let pose = Pose::from_parts(transform.translation, transform.rotation);
                let settings = if motion == BoxMotion::Dynamic {
                    settings
                } else {
                    PreviewBodySettings::default()
                };
                let builder = ColliderBuilder::new(shape.backend_shape(transform.scale));
                let mut collider = builder
                    .friction(settings.surface.friction.get())
                    .restitution(settings.surface.restitution.get())
                    .restitution_combine_rule(CoefficientCombineRule::Max);
                if let Some(mass) = settings.mass {
                    collider = collider.mass(mass.kilograms());
                }
                let is_lift = lift_index == Some(index);
                if motion == BoxMotion::Static && !is_lift {
                    world.insert_collider(collider.position(pose), None);
                    return None;
                }
                let builder = if is_lift {
                    RigidBodyBuilder::kinematic_position_based()
                } else {
                    RigidBodyBuilder::dynamic()
                };
                let (handle, _) = world.insert(builder.pose(pose), collider);
                if is_lift {
                    lift = Some(Lift {
                        handle,
                        start: pose,
                        tick: 0,
                    });
                }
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
            lift,
            failed: false,
        }
    }

    fn step(&mut self) {
        if self.failed {
            return;
        }
        if let Some(lift) = &mut self.lift {
            let Some(body) = self.world.bodies.get_mut(lift.handle) else {
                self.failed = true;
                return;
            };
            lift.tick = (lift.tick + 1).min(LIFT_WAIT + LIFT_RISE);
            let mut next = lift.start;
            next.translation.y += lift_offset(lift.tick);
            body.set_next_kinematic_position(next);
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
