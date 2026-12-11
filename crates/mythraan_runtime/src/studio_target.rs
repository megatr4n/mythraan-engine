use std::sync::Arc;

use mythraan_ecs::{Entity, World};

use crate::studio_edit::StudioId;

struct SceneIdentity(Arc<()>);

pub(crate) fn identify_scene(world: &mut World) {
    world.resources_mut().insert(SceneIdentity(Arc::new(())));
}

/// The stable identity of one authored object in a particular studio world.
///
/// Resolving again after restoration returns the new ECS generation. A different
/// world cannot resolve the target even if it contains the same local identifier.
#[derive(Clone)]
pub struct StudioTarget {
    scene: Arc<()>,
    local: u64,
}

impl StudioTarget {
    /// Captures a uniquely identified studio object from its live ECS handle.
    #[must_use]
    pub fn capture(world: &World, entity: Entity) -> Option<Self> {
        let scene = world.resources().get::<SceneIdentity>()?;
        let id = world.get::<StudioId>(entity)?;
        let target = Self {
            scene: Arc::clone(&scene.0),
            local: id.local,
        };
        (target.resolve(world) == Some(entity)).then_some(target)
    }

    /// Finds the object's current generation in the world that issued this target.
    #[must_use]
    pub fn resolve(&self, world: &World) -> Option<Entity> {
        if !self.belongs_to(world) {
            return None;
        }
        let mut matches = world
            .query::<&StudioId>()
            .filter(|(_, id)| id.local == self.local);
        let (entity, _) = matches.next()?;
        matches.next().is_none().then_some(entity)
    }

    pub(crate) fn belongs_to(&self, world: &World) -> bool {
        world
            .resources()
            .get::<SceneIdentity>()
            .is_some_and(|scene| Arc::ptr_eq(&scene.0, &self.scene))
    }

    pub(crate) fn is_vacant(&self, world: &World) -> bool {
        self.belongs_to(world)
            && !world
                .query::<&StudioId>()
                .any(|(_, id)| id.local == self.local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn(world: &mut World, local: u64) -> Entity {
        let entity = world.spawn().unwrap();
        world
            .insert(
                entity,
                StudioId {
                    local,
                    order: local,
                },
            )
            .unwrap();
        entity
    }

    #[test]
    fn history_target_follows_the_local_id_across_slot_reuse() {
        let mut world = World::new();
        identify_scene(&mut world);
        let original = spawn(&mut world, 7);
        let target = StudioTarget::capture(&world, original).unwrap();
        assert!(world.despawn(original));
        let unrelated = spawn(&mut world, 9);
        assert_eq!(unrelated.index(), original.index());
        assert!(StudioTarget::capture(&world, original).is_none());
        assert_eq!(target.resolve(&world), None);
        let restored = spawn(&mut world, 7);
        assert_eq!(target.resolve(&world), Some(restored));
    }

    #[test]
    fn history_target_rejects_other_scenes_and_ambiguous_ids() {
        let mut world = World::new();
        identify_scene(&mut world);
        let entity = spawn(&mut world, 7);
        let target = StudioTarget::capture(&world, entity).unwrap();
        let mut replacement = World::new();
        identify_scene(&mut replacement);
        assert_eq!(spawn(&mut replacement, 7), entity);
        assert_eq!(target.resolve(&replacement), None);
        spawn(&mut world, 7);
        assert_eq!(target.resolve(&world), None);
        assert!(StudioTarget::capture(&world, entity).is_none());
    }
}
