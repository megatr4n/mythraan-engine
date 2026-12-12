use mythraan_ecs::{Entity, World};
use mythraan_math::{aabb::Aabb, transform::Transform};
use mythraan_physics::{BoxMotion, BoxStartError, PreviewCuboid, PreviewGeometry};
use mythraan_render::scene::{MaterialRef, MeshRef};
use thiserror::Error;

use crate::{
    StudioCapsuleSize,
    studio_edit::{StudioId, studio_imported_bounds},
};

#[cfg(test)]
pub(crate) mod tests;

/// Marks the ball in the opt-in Studio sphere fixture.
pub struct StudioSphere;

impl StudioSphere {
    /// Radius of the authored and simulated ball in metres.
    pub const RADIUS: f32 = 0.5;
}

/// Marks a Studio capsule and identifies its built-in dimensions.
pub struct StudioCapsule;

impl StudioCapsule {
    /// Default capsule radius in metres.
    pub const RADIUS: f32 = 0.30;
    /// Default distance from the capsule center to either cap center in metres.
    pub const HALF_SEGMENT: f32 = 0.45;
}

pub(crate) fn preview_shape(world: &World, entity: Entity) -> PreviewGeometry {
    if let Some(size) = StudioCapsuleSize::for_entity(world, entity) {
        size.geometry()
    } else {
        authored_shape(world, entity)
    }
}

pub(crate) fn authored_shape(world: &World, entity: Entity) -> PreviewGeometry {
    if world.get::<StudioCapsule>(entity).is_some() {
        StudioCapsuleSize::default().geometry()
    } else if world.get::<StudioSphere>(entity).is_some() {
        PreviewGeometry::Sphere(StudioSphere::RADIUS)
    } else {
        PreviewGeometry::Cuboid
    }
}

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

impl StudioColliderRole {
    fn motion(self) -> BoxMotion {
        match self {
            Self::Dynamic => BoxMotion::Dynamic,
            Self::Static | Self::Lift => BoxMotion::Static,
        }
    }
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
        if preview_shape(world, entity) != PreviewGeometry::Cuboid {
            return None;
        }
        let transform = shape_pose(world, entity, role).ok()?;
        let shape = role.motion().cuboid(transform).ok()?;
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
    let role = match motion {
        BoxMotion::Dynamic => StudioColliderRole::Dynamic,
        BoxMotion::Static => StudioColliderRole::Static,
    };
    collider_pose(world, entity, role)
}

/// Checks whether a live prop supports the requested preview collider role.
///
/// # Errors
///
/// Returns the reason the role or geometry cannot enter the preview.
pub fn validate_studio_collider(
    world: &World,
    entity: Entity,
    role: StudioColliderRole,
) -> Result<(), StudioSimulationUnavailable> {
    collider_pose(world, entity, role).map(|_| ())
}

fn collider_pose(
    world: &World,
    entity: Entity,
    role: StudioColliderRole,
) -> Result<Transform, StudioSimulationUnavailable> {
    let pose = shape_pose(world, entity, role)?;
    preview_shape(world, entity).validate(pose, role.motion())?;
    Ok(pose)
}

fn root_pose(world: &World, entity: Entity) -> Result<Transform, StudioSimulationUnavailable> {
    let pose = *world
        .get::<Transform>(entity)
        .ok_or(StudioSimulationUnavailable::UnsupportedSelection)?;
    if world.get::<StudioId>(entity).is_none()
        || world.parent(entity).is_some()
        || world.children(entity).is_some()
    {
        return Err(StudioSimulationUnavailable::UnsupportedSelection);
    }
    Ok(pose)
}

fn built_in_pose(world: &World, entity: Entity) -> Result<Transform, StudioSimulationUnavailable> {
    if world.get::<MeshRef>(entity).is_none() || world.get::<MaterialRef>(entity).is_none() {
        return Err(StudioSimulationUnavailable::UnsupportedSelection);
    }
    root_pose(world, entity)
}

fn shape_pose(
    world: &World,
    entity: Entity,
    role: StudioColliderRole,
) -> Result<Transform, StudioSimulationUnavailable> {
    let Some(bounds) = studio_imported_bounds(world, entity) else {
        return built_in_pose(world, entity);
    };
    if role != StudioColliderRole::Static {
        return Err(StudioSimulationUnavailable::UnsupportedSelection);
    }
    imported_collider_pose(bounds, root_pose(world, entity)?)
}

fn imported_collider_pose(
    bounds: Aabb,
    root: Transform,
) -> Result<Transform, StudioSimulationUnavailable> {
    use StudioSimulationUnavailable::InvalidTransform;

    if !bounds.min.is_finite()
        || !bounds.max.is_finite()
        || !root.translation.is_finite()
        || !root.scale.is_finite()
        || !root.rotation.is_normalized()
    {
        return Err(InvalidTransform);
    }
    let min = bounds.min.as_dvec3();
    let max = bounds.max.as_dvec3();
    let scale = root.scale.as_dvec3();
    let local_center = (min + max) * 0.5;
    let center = root.translation.as_dvec3() + root.rotation.as_dquat() * (scale * local_center);
    let dimensions = (max - min) * scale.abs();
    let limit = f64::from(f32::MAX);
    if dimensions.min_element() <= 0.0
        || dimensions.max_element() > limit
        || center.abs().max_element() > limit
    {
        return Err(InvalidTransform);
    }
    let pose = Transform {
        translation: center.as_vec3(),
        rotation: root.rotation,
        scale: dimensions.as_vec3(),
    };
    BoxMotion::Static.validate(pose)?;
    Ok(pose)
}
