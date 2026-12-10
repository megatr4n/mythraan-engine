use mythraan_ecs::World;
use mythraan_math::transform::{GlobalTransform, Transform};
use mythraan_render::scene::{MaterialRef, MeshRef};

use crate::studio_edit::{ImportedStudioMesh, StudioId};

use super::super::walk_collision::Obstacle;

#[cfg(test)]
mod tests;

pub(in crate::studio) fn refresh(world: &World, colliders: &mut Vec<Obstacle>) {
    colliders.clear();
    // Studio's named, renderable props without imported geometry all use the unit cube.
    colliders.extend(
        world
            .query::<(&StudioId, &MeshRef, &Transform, &GlobalTransform)>()
            .filter_map(|(entity, (_, _, local, global))| {
                if local.scale.min_element() <= 0.0
                    || world.get::<MaterialRef>(entity).is_none()
                    || world.get::<ImportedStudioMesh>(entity).is_some()
                {
                    return None;
                }
                Obstacle::from_model(global.0)
            }),
    );
}
