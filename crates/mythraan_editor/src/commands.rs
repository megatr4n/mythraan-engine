use mythraan_ecs::{Entity, World};
use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};

/// A validated local transform edit bound to an exact entity generation.
#[derive(Clone, Copy)]
pub struct TransformEdit {
    entity: Entity,
    before: Transform,
    after: Transform,
}

impl TransformEdit {
    /// Changes the position while preserving the exact rotation and scale.
    pub(crate) fn translated(world: &World, entity: Entity, translation: Vec3) -> Option<Self> {
        let before = *world.get::<Transform>(entity)?;
        (translation.is_finite() && translation != before.translation).then_some(Self {
            entity,
            before,
            after: Transform {
                translation,
                ..before
            },
        })
    }

    /// Builds an edit for the current entity value.
    /// Returns none for stale entities, invalid transforms or unchanged values.
    pub fn new(world: &World, entity: Entity, mut after: Transform) -> Option<Self> {
        let before = *world.get::<Transform>(entity)?;
        if !after.translation.is_finite()
            || !after.scale.is_finite()
            || after.scale.min_element() <= 0.0
            || !after.rotation.is_finite()
            || after.rotation.length_squared() <= f32::EPSILON
        {
            return None;
        }
        after.rotation = normalize(after.rotation)?;
        (before != after).then_some(Self {
            entity,
            before,
            after,
        })
    }

    /// Applies the edit if its source value and entity generation still match.
    pub fn apply(self, world: &mut World) -> bool {
        self.replace(world, self.before, self.after)
    }

    /// Reverts the edit if the entity still holds the value written by this edit.
    pub fn revert(self, world: &mut World) -> bool {
        self.replace(world, self.after, self.before)
    }

    fn replace(self, world: &mut World, expected: Transform, value: Transform) -> bool {
        if world.get::<Transform>(self.entity) != Some(&expected) {
            return false;
        }
        if let Some(transform) = world.get_mut::<Transform>(self.entity) {
            *transform = value;
            return true;
        }
        false
    }
}

fn normalize(rotation: Quat) -> Option<Quat> {
    rotation
        .length_squared()
        .is_finite()
        .then(|| rotation.normalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

    #[test]
    fn edits_are_reversible_and_entity_specific() {
        let mut world = World::new();
        let selected = world.spawn().unwrap();
        let other = world.spawn().unwrap();
        for entity in [selected, other] {
            world.insert(entity, Transform::IDENTITY).unwrap();
        }
        let moved = Transform {
            translation: Vec3::X,
            ..Transform::IDENTITY
        };
        let edit = TransformEdit::new(&world, selected, moved).unwrap();
        assert!(edit.apply(&mut world));
        assert!(!edit.apply(&mut world));
        assert_eq!(world.get::<Transform>(selected), Some(&moved));
        assert_eq!(world.get::<Transform>(other), Some(&Transform::IDENTITY));
        assert!(edit.revert(&mut world));
        assert!(world.despawn(selected));
        let reused = world.spawn().unwrap();
        world.insert(reused, Transform::IDENTITY).unwrap();
        assert_eq!(reused.index(), selected.index());
        assert!(!edit.apply(&mut world));
        assert_eq!(world.get::<Transform>(reused), Some(&Transform::IDENTITY));
    }

    #[test]
    fn only_finite_invertible_edits_are_accepted() {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        for invalid in [
            Transform {
                translation: Vec3::NAN,
                ..Transform::IDENTITY
            },
            Transform {
                scale: Vec3::ZERO,
                ..Transform::IDENTITY
            },
            Transform {
                rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
                ..Transform::IDENTITY
            },
        ] {
            assert!(TransformEdit::new(&world, entity, invalid).is_none());
        }
    }
}
