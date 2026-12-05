use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_runtime::{StudioPropSnapshot, StudioTarget};
use mythraan_scene::LocalTransformRecord;

use super::TransformEdit;

/// A reversible edit of one authored studio object.
///
/// Apply at a frame boundary. The command follows the stable identifier across
/// restoration and verifies the current value before writing.
pub struct SceneEdit(Edit);

enum Edit {
    Transform {
        target: StudioTarget,
        before: Transform,
        after: Transform,
    },
    Presence {
        prop: StudioPropSnapshot,
        present_on_apply: bool,
    },
}

impl SceneEdit {
    pub(crate) fn target(&self) -> &StudioTarget {
        match &self.0 {
            Edit::Transform { target, .. } => target,
            Edit::Presence { prop, .. } => prop.target(),
        }
    }

    /// Captures a validated transform edit or an already completed gesture.
    #[must_use]
    pub fn transform(
        world: &World,
        entity: Entity,
        before: Transform,
        after: Transform,
    ) -> Option<Self> {
        if before == after {
            return None;
        }
        let target = StudioTarget::capture(world, entity)?;
        Transform::try_from(LocalTransformRecord::from(before)).ok()?;
        Transform::try_from(LocalTransformRecord::from(after)).ok()?;
        Some(Self(Edit::Transform {
            target,
            before,
            after,
        }))
    }

    /// Records a prop that the studio has already inserted.
    #[must_use]
    pub fn added(world: &World, entity: Entity) -> Option<Self> {
        let prop = StudioPropSnapshot::capture(world, entity)?;
        Some(Self(Edit::Presence {
            prop,
            present_on_apply: true,
        }))
    }

    /// Captures a prop before deleting it.
    #[must_use]
    pub fn delete(world: &World, entity: Entity) -> Option<Self> {
        let prop = StudioPropSnapshot::capture(world, entity)?;
        Some(Self(Edit::Presence {
            prop,
            present_on_apply: false,
        }))
    }

    /// Checks that the world already reflects the result of this command.
    #[must_use]
    pub fn is_applied(&self, world: &World) -> bool {
        match &self.0 {
            Edit::Transform { target, after, .. } => {
                flat_entity(target, world).and_then(|entity| world.get::<Transform>(entity))
                    == Some(after)
            }
            Edit::Presence {
                prop,
                present_on_apply: true,
            } => prop.is_present(world),
            Edit::Presence {
                prop,
                present_on_apply: false,
            } => prop.is_absent(world),
        }
    }

    /// Applies the edit if the source state still matches.
    pub fn apply(&mut self, world: &mut World) -> bool {
        self.change(world, true)
    }

    /// Reverts the edit if its result still matches.
    pub fn revert(&mut self, world: &mut World) -> bool {
        self.change(world, false)
    }

    fn change(&mut self, world: &mut World, forward: bool) -> bool {
        match &mut self.0 {
            Edit::Transform {
                target,
                before,
                after,
            } => {
                let Some(entity) = flat_entity(target, world) else {
                    return false;
                };
                let (before, after) = if forward {
                    (*before, *after)
                } else {
                    (*after, *before)
                };
                TransformEdit {
                    entity,
                    before,
                    after,
                }
                .apply(world)
            }
            Edit::Presence {
                prop,
                present_on_apply,
            } if *present_on_apply == forward => prop.restore(world).is_some(),
            Edit::Presence { prop, .. } => prop.remove(world),
        }
    }
}

fn flat_entity(target: &StudioTarget, world: &World) -> Option<Entity> {
    let entity = target.resolve(world)?;
    (world.parent(entity).is_none() && world.children(entity).is_none()).then_some(entity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::{Quat, Vec3};
    use mythraan_runtime::{
        STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
    };
    use mythraan_scene::{SceneDocument, SceneObject};

    #[test]
    fn history_command_checks_expected_transform_before_changing_it() {
        let document = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Cube".to_owned(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _resources) = studio_world_from_document(&document).unwrap();
        let entity = world.query::<&Transform>().next().unwrap().0;
        let before = Transform::IDENTITY;
        let invalid = Transform {
            scale: Vec3::ZERO,
            ..before
        };
        assert!(SceneEdit::transform(&world, entity, before, invalid).is_none());
        let after = Transform {
            translation: Vec3::X,
            rotation: -Quat::from_rotation_y(0.37),
            scale: Vec3::new(2.0, 1.0, 0.5),
        };
        let mut edit = SceneEdit::transform(&world, entity, before, after).unwrap();
        assert!(edit.apply(&mut world));
        assert!(!edit.apply(&mut world));
        assert_eq!(world.get::<Transform>(entity), Some(&after));
        assert!(edit.is_applied(&world));
        assert!(edit.revert(&mut world));
        assert!(!edit.revert(&mut world));
        assert_eq!(world.get::<Transform>(entity), Some(&before));
    }
}
