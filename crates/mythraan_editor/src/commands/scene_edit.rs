use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_runtime::{
    StudioCapsule, StudioPropSnapshot, StudioSphere, StudioTarget, studio_imported_bounds,
};
use mythraan_scene::{
    LocalTransformRecord, ScenePhysicsMass, ScenePhysicsRole, ScenePhysicsSurface,
};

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
    PhysicsRole {
        target: StudioTarget,
        before: Option<ScenePhysicsRole>,
        after: Option<ScenePhysicsRole>,
    },
    PhysicsSurface {
        target: StudioTarget,
        before: ScenePhysicsSurface,
        after: ScenePhysicsSurface,
    },
    PhysicsMass {
        target: StudioTarget,
        before: Option<ScenePhysicsMass>,
        after: Option<ScenePhysicsMass>,
    },
    Presence {
        prop: StudioPropSnapshot,
        present_on_apply: bool,
    },
}

impl SceneEdit {
    pub(crate) fn target(&self) -> &StudioTarget {
        match &self.0 {
            Edit::Transform { target, .. }
            | Edit::PhysicsRole { target, .. }
            | Edit::PhysicsSurface { target, .. }
            | Edit::PhysicsMass { target, .. } => target,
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

    /// Captures an authored physics assignment, or clears it with `None`.
    ///
    /// Returns none for stale targets, unsupported roles, or unchanged assignments.
    #[must_use]
    pub fn physics_role(
        world: &World,
        entity: Entity,
        after: Option<ScenePhysicsRole>,
    ) -> Option<Self> {
        let target = StudioTarget::capture(world, entity)?;
        flat_entity(&target, world)?;
        let before = world.get::<ScenePhysicsRole>(entity).copied();
        if before == after
            || ((world.get::<StudioSphere>(entity).is_some()
                || world.get::<StudioCapsule>(entity).is_some())
                && after.is_some_and(|role| role != ScenePhysicsRole::Dynamic))
            || (after.is_some_and(|role| role != ScenePhysicsRole::Static)
                && studio_imported_bounds(world, entity).is_some())
        {
            return None;
        }
        Some(Self(Edit::PhysicsRole {
            target,
            before,
            after,
        }))
    }

    /// Captures a validated contact-coefficient edit for an authored built-in prop.
    #[must_use]
    pub fn physics_surface(
        world: &World,
        entity: Entity,
        after: ScenePhysicsSurface,
    ) -> Option<Self> {
        let target = StudioTarget::capture(world, entity)?;
        let (_, before) = surface_target(&target, world)?;
        let after = ScenePhysicsSurface::new(after.friction(), after.restitution())?;
        (before != after).then_some(Self(Edit::PhysicsSurface {
            target,
            before,
            after,
        }))
    }

    /// Captures an explicit mass for an authored built-in prop, or returns it to Auto.
    #[must_use]
    pub fn physics_mass(
        world: &World,
        entity: Entity,
        after: Option<ScenePhysicsMass>,
    ) -> Option<Self> {
        let target = StudioTarget::capture(world, entity)?;
        let entity = built_in_target(&target, world)?;
        if world.get::<StudioSphere>(entity).is_some()
            || world.get::<StudioCapsule>(entity).is_some()
        {
            return None;
        }
        let before = world.get::<ScenePhysicsMass>(entity).copied();
        if let Some(mass) = after {
            ScenePhysicsMass::new(mass.kilograms())?;
        }
        (before != after).then_some(Self(Edit::PhysicsMass {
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
            Edit::PhysicsRole { target, after, .. } => flat_entity(target, world)
                .is_some_and(|entity| world.get::<ScenePhysicsRole>(entity).copied() == *after),
            Edit::PhysicsSurface { target, after, .. } => {
                surface_target(target, world).is_some_and(|(_, surface)| surface == *after)
            }
            Edit::PhysicsMass { target, after, .. } => built_in_target(target, world)
                .is_some_and(|entity| world.get::<ScenePhysicsMass>(entity).copied() == *after),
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
            Edit::PhysicsRole {
                target,
                before,
                after,
            } => {
                let Some(entity) = flat_entity(target, world) else {
                    return false;
                };
                let (expected, value) = if forward {
                    (*before, *after)
                } else {
                    (*after, *before)
                };
                if world.get::<ScenePhysicsRole>(entity).copied() != expected {
                    return false;
                }
                if let Some(role) = value {
                    world.insert(entity, role).is_ok()
                } else {
                    world.remove::<ScenePhysicsRole>(entity).is_some()
                }
            }
            Edit::PhysicsSurface {
                target,
                before,
                after,
            } => {
                let Some((entity, current)) = surface_target(target, world) else {
                    return false;
                };
                let (expected, value) = if forward {
                    (*before, *after)
                } else {
                    (*after, *before)
                };
                if current != expected {
                    return false;
                }
                if value == ScenePhysicsSurface::default() {
                    world.remove::<ScenePhysicsSurface>(entity).is_some()
                } else {
                    world.insert(entity, value).is_ok()
                }
            }
            Edit::PhysicsMass {
                target,
                before,
                after,
            } => {
                let Some(entity) = built_in_target(target, world) else {
                    return false;
                };
                let (expected, value) = if forward {
                    (*before, *after)
                } else {
                    (*after, *before)
                };
                if world.get::<ScenePhysicsMass>(entity).copied() != expected {
                    return false;
                }
                if let Some(mass) = value {
                    world.insert(entity, mass).is_ok()
                } else {
                    world.remove::<ScenePhysicsMass>(entity).is_some()
                }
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

fn built_in_target(target: &StudioTarget, world: &World) -> Option<Entity> {
    let entity = flat_entity(target, world)?;
    studio_imported_bounds(world, entity)
        .is_none()
        .then_some(entity)
}

fn surface_target(target: &StudioTarget, world: &World) -> Option<(Entity, ScenePhysicsSurface)> {
    let entity = built_in_target(target, world)?;
    let surface = world
        .get::<ScenePhysicsSurface>(entity)
        .copied()
        .unwrap_or_default();
    Some((entity, surface))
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
    fn surface_edits_follow_saved_revisions_and_role_changes() {
        use crate::SceneHistory;
        use mythraan_scene::{ScenePhysicsRole::Dynamic, ScenePhysicsSurface};

        let document = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Cube".into(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let entity = mythraan_runtime::studio_outliner(&world)[0].0;
        let target = StudioTarget::capture(&world, entity).unwrap();
        let mut history = SceneHistory::default();
        let surface = ScenePhysicsSurface::new(0.8, 0.6).unwrap();
        let edit = SceneEdit::physics_surface(&world, entity, surface).unwrap();
        history.execute(&mut world, edit).unwrap();
        assert!(history.is_dirty());
        history.mark_saved();
        assert!(SceneEdit::physics_surface(&world, entity, surface).is_none());

        let role = SceneEdit::physics_role(&world, entity, Some(Dynamic)).unwrap();
        history.execute(&mut world, role).unwrap();
        assert_eq!(world.get(entity), Some(&surface));
        assert!(history.undo(&mut world).unwrap());
        assert!(!history.is_dirty());

        let reset =
            SceneEdit::physics_surface(&world, entity, ScenePhysicsSurface::default()).unwrap();
        history.execute(&mut world, reset).unwrap();
        assert!(history.is_dirty());
        assert_eq!(world.get::<ScenePhysicsSurface>(entity), None);
        assert!(history.undo(&mut world).unwrap());
        assert_eq!(world.get(entity), Some(&surface));
        assert!(!history.is_dirty());
        assert!(history.redo(&mut world).unwrap());
        assert_eq!(world.get::<ScenePhysicsSurface>(entity), None);
        assert!(history.undo(&mut world).unwrap());

        let deletion = SceneEdit::delete(&world, entity).unwrap();
        history.execute(&mut world, deletion).unwrap();
        assert!(history.undo(&mut world).unwrap());
        let restored = target.resolve(&world).unwrap();
        assert_ne!(restored, entity);
        assert_eq!(world.get(restored), Some(&surface));
        assert!(SceneEdit::physics_surface(&world, entity, surface).is_none());
        assert!(!history.is_dirty());
    }

    #[test]
    fn sphere_accepts_only_dynamic_or_off_and_uses_automatic_mass() {
        let document = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Ball".into(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let ball = mythraan_runtime::studio_outliner(&world)[0].0;
        world.insert(ball, StudioSphere).unwrap();
        for role in [ScenePhysicsRole::Static, ScenePhysicsRole::Lift] {
            assert!(SceneEdit::physics_role(&world, ball, Some(role)).is_none());
        }
        assert!(SceneEdit::physics_mass(&world, ball, ScenePhysicsMass::new(0.5)).is_none());
        assert!(
            SceneEdit::physics_role(&world, ball, Some(ScenePhysicsRole::Dynamic))
                .unwrap()
                .apply(&mut world)
        );
        assert!(
            SceneEdit::physics_role(&world, ball, None)
                .unwrap()
                .apply(&mut world)
        );
    }

    #[test]
    fn mass_edits_follow_saved_revisions_roles_and_restored_targets() {
        use crate::SceneHistory;

        let document = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Cube".into(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let entity = mythraan_runtime::studio_outliner(&world)[0].0;
        let target = StudioTarget::capture(&world, entity).unwrap();
        let mut history = SceneHistory::default();
        let mass = ScenePhysicsMass::new(1.0).unwrap();
        assert!(SceneEdit::physics_mass(&world, entity, None).is_none());
        let edit = SceneEdit::physics_mass(&world, entity, Some(mass)).unwrap();
        history.execute(&mut world, edit).unwrap();
        assert_eq!(world.get(entity), Some(&mass));
        assert!(history.is_dirty());
        history.mark_saved();
        assert!(SceneEdit::physics_mass(&world, entity, Some(mass)).is_none());

        let role = SceneEdit::physics_role(&world, entity, Some(ScenePhysicsRole::Static)).unwrap();
        history.execute(&mut world, role).unwrap();
        assert_eq!(world.get(entity), Some(&mass));
        assert!(history.undo(&mut world).unwrap());
        assert!(!history.is_dirty());

        let reset = SceneEdit::physics_mass(&world, entity, None).unwrap();
        history.execute(&mut world, reset).unwrap();
        assert!(history.is_dirty());
        assert_eq!(world.get::<ScenePhysicsMass>(entity), None);
        assert!(history.undo(&mut world).unwrap());
        assert_eq!(world.get(entity), Some(&mass));
        assert!(!history.is_dirty());
        assert!(history.redo(&mut world).unwrap());
        assert_eq!(world.get::<ScenePhysicsMass>(entity), None);
        assert!(history.undo(&mut world).unwrap());

        let deletion = SceneEdit::delete(&world, entity).unwrap();
        history.execute(&mut world, deletion).unwrap();
        assert!(history.undo(&mut world).unwrap());
        let restored = target.resolve(&world).unwrap();
        assert_ne!(restored, entity);
        assert_eq!(world.get(restored), Some(&mass));
        assert!(SceneEdit::physics_mass(&world, entity, Some(mass)).is_none());
        assert!(!history.is_dirty());
    }

    #[test]
    fn role_edits_follow_saved_history_and_preserve_roles_after_delete_undo() {
        use crate::SceneHistory;
        use mythraan_scene::ScenePhysicsRole::{Dynamic, Static};

        let document = SceneDocument::new(
            13,
            vec![SceneObject {
                id: 12,
                name: "Cube".into(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let entity = mythraan_runtime::studio_outliner(&world)[0].0;
        let target = StudioTarget::capture(&world, entity).unwrap();
        let mut history = SceneHistory::default();
        let role = SceneEdit::physics_role(&world, entity, Some(Dynamic)).unwrap();
        history.execute(&mut world, role).unwrap();
        assert!(history.is_dirty());
        history.mark_saved();
        assert!(SceneEdit::physics_role(&world, entity, Some(Dynamic)).is_none());
        let role = SceneEdit::physics_role(&world, entity, Some(Static)).unwrap();
        history.execute(&mut world, role).unwrap();
        assert!(history.is_dirty());
        assert!(history.undo(&mut world).unwrap());
        assert!(!history.is_dirty());
        assert_eq!(world.get(entity), Some(&Dynamic));
        assert!(history.redo(&mut world).unwrap());
        assert_eq!(world.get(entity), Some(&Static));

        let deletion = SceneEdit::delete(&world, entity).unwrap();
        history.execute(&mut world, deletion).unwrap();
        assert!(history.undo(&mut world).unwrap());
        let replacement = target.resolve(&world).unwrap();
        assert_ne!(replacement, entity);
        assert!(SceneEdit::physics_role(&world, entity, None).is_none());
        assert_eq!(world.get(replacement), Some(&Static));
        let clear = SceneEdit::physics_role(&world, replacement, None).unwrap();
        history.execute(&mut world, clear).unwrap();
        assert_eq!(
            world.get::<mythraan_scene::ScenePhysicsRole>(replacement),
            None
        );
        assert!(history.undo(&mut world).unwrap());
        assert_eq!(world.get(replacement), Some(&Static));
    }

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
