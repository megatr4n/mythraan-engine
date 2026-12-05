use mythraan_ecs::{Entity, World};
use mythraan_math::{glam::Quat, transform::Transform};

mod history;
mod scene_edit;

pub use history::{HistoryError, SceneHistory};
pub use scene_edit::SceneEdit;

/// A validated local transform edit bound to an exact entity generation.
#[derive(Clone, Copy)]
pub struct TransformEdit {
    entity: Entity,
    before: Transform,
    pub(crate) after: Transform,
}

impl TransformEdit {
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

pub(crate) fn record_transform(
    history: &mut SceneHistory,
    world: &mut World,
    entity: Entity,
    before: Transform,
) {
    let Some(&after) = world.get::<Transform>(entity) else {
        return;
    };
    let Some(edit) = SceneEdit::transform(world, entity, before, after) else {
        return;
    };
    if let Err(error) = history.record_applied(world, edit) {
        TransformEdit {
            entity,
            before,
            after,
        }
        .revert(world);
        eprintln!("could not record transform: {error}");
    }
}

/// Tracks the exact source and latest applied value of one flat studio prop.
pub(crate) struct DragTransform {
    pub(crate) entity: Entity,
    pub(crate) start: Transform,
    current: Transform,
}

impl DragTransform {
    pub(crate) fn begin(world: &World, entity: Entity) -> Option<Self> {
        if world.parent(entity).is_some() {
            return None;
        }
        let start = *world.get::<Transform>(entity)?;
        Some(Self {
            entity,
            start,
            current: start,
        })
    }

    pub(crate) fn matches(&self, world: &World, selected: Option<Entity>) -> bool {
        selected == Some(self.entity)
            && world.parent(self.entity).is_none()
            && world.get::<Transform>(self.entity) == Some(&self.current)
    }

    pub(crate) fn apply(&mut self, world: &mut World, after: Transform) {
        if after == self.current
            || !after.translation.is_finite()
            || world.parent(self.entity).is_some()
        {
            return;
        }
        let edit = TransformEdit {
            entity: self.entity,
            before: self.current,
            after,
        };
        if edit.apply(world) {
            self.current = after;
        }
    }

    pub(crate) fn cancel(mut self, world: &mut World) {
        self.apply(world, self.start);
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
