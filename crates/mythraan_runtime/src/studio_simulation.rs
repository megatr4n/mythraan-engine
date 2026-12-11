use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_physics::{BoxMotion, BoxStartError, PreviewCuboid};
use mythraan_render::scene::{MaterialRef, MeshRef};
use thiserror::Error;

use crate::studio_edit::{ImportedStudioMesh, StudioId, StudioModel};

#[cfg(test)]
pub(crate) mod tests;

/// How a collider participates in the Studio preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StudioColliderRole {
    /// Responds to gravity and contacts.
    Dynamic,
    /// Remains at its authored pose.
    Static,
    /// Follows the kinematic lift trajectory.
    Lift,
}

/// A live or authored collider for the Studio diagnostics overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StudioCollider {
    /// The prop that owns the collider.
    pub entity: Entity,
    /// Its oriented cuboid in world space.
    pub shape: PreviewCuboid,
    /// The selected or active preview role.
    pub role: StudioColliderRole,
}

impl StudioCollider {
    /// Describes an eligible prop at its authored pose before a simulation starts.
    #[must_use]
    pub fn authored(world: &World, entity: Entity, role: StudioColliderRole) -> Option<Self> {
        let motion = match role {
            StudioColliderRole::Dynamic => BoxMotion::Dynamic,
            StudioColliderRole::Static | StudioColliderRole::Lift => BoxMotion::Static,
        };
        let transform = eligible_pose(world, entity).ok()?;
        let shape = motion.cuboid(transform).ok()?;
        Some(Self {
            entity,
            shape,
            role,
        })
    }
}

/// Why the selected object cannot start Studio simulation.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum StudioSimulationUnavailable {
    /// The selection is missing or does not identify a standalone built-in prop.
    #[error("Select a built-in cube, wall, or pillar without a parent or children.")]
    UnsupportedSelection,
    /// The transform cannot produce a valid body.
    #[error("The selected object's transform cannot form a valid collider.")]
    InvalidTransform,
    /// The selected prop already extends through the floor.
    #[error("The selected object intersects the floor. Raise it before starting simulation.")]
    BelowFloor,
}

impl From<BoxStartError> for StudioSimulationUnavailable {
    fn from(error: BoxStartError) -> Self {
        match error {
            BoxStartError::InvalidPose => Self::InvalidTransform,
            BoxStartError::BelowFloor => Self::BelowFloor,
        }
    }
}

/// Reports whether a live built-in Studio prop can start simulation.
#[must_use]
pub fn studio_can_simulate(world: &World, entity: Entity) -> bool {
    validate_studio_simulation(world, entity).is_ok()
}

/// Checks whether the selected object can begin a preview on the Studio floor.
///
/// # Errors
///
/// Returns a reason for an unsupported selection, invalid transform, or initial floor overlap.
pub fn validate_studio_simulation(
    world: &World,
    entity: Entity,
) -> Result<(), StudioSimulationUnavailable> {
    validate_studio_body(world, entity, BoxMotion::Dynamic)
}

/// Checks whether a live Studio prop can start with the requested physics role.
///
/// # Errors
///
/// Returns a reason when the prop or its transform is unsuitable for the role.
pub fn validate_studio_body(
    world: &World,
    entity: Entity,
    motion: BoxMotion,
) -> Result<(), StudioSimulationUnavailable> {
    box_pose(world, entity, motion).map(|_| ())
}

pub(crate) fn box_pose(
    world: &World,
    entity: Entity,
    motion: BoxMotion,
) -> Result<Transform, StudioSimulationUnavailable> {
    let pose = eligible_pose(world, entity)?;
    motion.validate(pose)?;
    Ok(pose)
}

fn eligible_pose(world: &World, entity: Entity) -> Result<Transform, StudioSimulationUnavailable> {
    let pose = *world
        .get::<Transform>(entity)
        .ok_or(StudioSimulationUnavailable::UnsupportedSelection)?;
    if world.get::<StudioId>(entity).is_none()
        || world.get::<MeshRef>(entity).is_none()
        || world.get::<MaterialRef>(entity).is_none()
        || world.get::<ImportedStudioMesh>(entity).is_some()
        || world.get::<StudioModel>(entity).is_some()
        || world.parent(entity).is_some()
        || world.children(entity).is_some()
    {
        return Err(StudioSimulationUnavailable::UnsupportedSelection);
    }
    Ok(pose)
}
