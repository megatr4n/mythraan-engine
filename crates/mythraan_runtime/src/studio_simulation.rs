use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_physics::FallingCube;
use mythraan_render::scene::{MaterialRef, MeshRef};

use crate::studio_edit::{ImportedStudioMesh, StudioId, StudioModel};

#[cfg(test)]
pub(crate) mod tests;

/// Reports whether a live Studio prop can be used in the cube simulation preview.
#[must_use]
pub fn studio_can_simulate(world: &World, entity: Entity) -> bool {
    cube_pose(world, entity).is_some()
}

pub(crate) fn cube_pose(world: &World, entity: Entity) -> Option<Transform> {
    let pose = *world.get::<Transform>(entity)?;
    (world.get::<StudioId>(entity).is_some()
        && world.get::<MeshRef>(entity).is_some()
        && world.get::<MaterialRef>(entity).is_some()
        && world.get::<ImportedStudioMesh>(entity).is_none()
        && world.get::<StudioModel>(entity).is_none()
        && world.parent(entity).is_none()
        && world.children(entity).is_none()
        && FallingCube::supports(pose))
    .then_some(pose)
}
