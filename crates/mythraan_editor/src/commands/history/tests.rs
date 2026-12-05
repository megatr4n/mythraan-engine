use super::*;
use mythraan_math::{glam::Vec3, transform::Transform};
use mythraan_runtime::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioTarget, studio_world_from_document,
};
use mythraan_scene::{SceneDocument, SceneObject};

fn document(ids: &[u64]) -> SceneDocument {
    let objects = ids
        .iter()
        .map(|&id| SceneObject {
            id,
            name: format!("Cube {id}"),
            transform: Transform::IDENTITY.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        })
        .collect();
    SceneDocument::new(100, objects).unwrap()
}

#[test]
fn history_returns_to_the_saved_revision_in_both_directions() {
    let (mut world, _resources) = studio_world_from_document(&document(&[1])).unwrap();
    let entity = world.query::<&Transform>().next().unwrap().0;
    let mut history = SceneHistory::default();
    assert!(!history.is_dirty());
    assert!(!history.undo(&mut world).unwrap());
    assert!(!history.redo(&mut world).unwrap());
    let before = Transform::IDENTITY;
    let after = Transform {
        translation: Vec3::X,
        ..before
    };
    let change = SceneEdit::transform(&world, entity, before, after).unwrap();
    history.execute(&mut world, change).unwrap();
    assert!(history.is_dirty());
    history.mark_saved();
    assert!(!history.is_dirty());
    assert!(history.undo(&mut world).unwrap());
    assert!(history.is_dirty());
    assert!(history.redo(&mut world).unwrap());
    assert!(!history.is_dirty());
}

#[test]
fn history_replays_add_move_and_delete_after_another_entity_reuses_the_slot() {
    let (mut world, _resources) = studio_world_from_document(&document(&[4, 17])).unwrap();
    let mut entities: Vec<_> = world
        .query::<&Transform>()
        .map(|(entity, _)| entity)
        .collect();
    entities.sort_unstable_by_key(|entity| entity.index());
    let [untouched, cube] = entities.as_slice() else {
        panic!("expected two studio props");
    };
    let target = StudioTarget::capture(&world, *cube).unwrap();
    let mut history = SceneHistory::default();
    let add = SceneEdit::added(&world, *cube).unwrap();
    history.record_applied(&world, add).unwrap();
    let before = Transform::IDENTITY;
    let after = Transform {
        translation: Vec3::new(8.0, 2.0, 1.0),
        ..before
    };
    let move_cube = SceneEdit::transform(&world, *cube, before, after).unwrap();
    history.execute(&mut world, move_cube).unwrap();
    history.mark_saved();
    let delete = SceneEdit::delete(&world, *cube).unwrap();
    history.execute(&mut world, delete).unwrap();
    assert!(history.is_dirty());
    assert!(target.resolve(&world).is_none());

    let unrelated = world.spawn().unwrap();
    assert_eq!(unrelated.index(), cube.index());
    assert_ne!(unrelated.generation(), cube.generation());
    assert!(history.undo(&mut world).unwrap());
    let restored = target.resolve(&world).unwrap();
    assert_ne!(restored, *cube);
    assert_ne!(restored, unrelated);
    assert_eq!(world.get::<Transform>(restored), Some(&after));
    assert!(!history.is_dirty());

    assert!(history.undo(&mut world).unwrap());
    assert_eq!(world.get::<Transform>(restored), Some(&before));
    assert!(history.undo(&mut world).unwrap());
    assert!(target.resolve(&world).is_none());
    assert!(!history.can_undo());
    assert!(!history.undo(&mut world).unwrap());

    assert!(history.redo(&mut world).unwrap());
    let added_again = target.resolve(&world).unwrap();
    assert_ne!(added_again, restored);
    assert_eq!(world.get::<Transform>(added_again), Some(&before));
    assert!(history.redo(&mut world).unwrap());
    assert_eq!(world.get::<Transform>(added_again), Some(&after));
    assert!(!history.is_dirty());
    assert!(history.redo(&mut world).unwrap());
    assert!(target.resolve(&world).is_none());
    assert!(history.is_dirty());
    assert!(!history.can_redo());
    assert_eq!(world.get::<Transform>(*untouched), Some(&before));
    assert!(world.is_alive(unrelated));
}

#[test]
fn history_truncates_redo_without_reusing_the_saved_revision() {
    let (mut world, _resources) = studio_world_from_document(&document(&[1])).unwrap();
    let entity = world.query::<&Transform>().next().unwrap().0;
    let mut history = SceneHistory::default();
    let before = Transform::IDENTITY;
    let saved = Transform {
        translation: Vec3::X,
        ..before
    };
    let branch = Transform {
        translation: Vec3::Z,
        ..before
    };
    let first = SceneEdit::transform(&world, entity, before, saved).unwrap();
    history.execute(&mut world, first).unwrap();
    history.mark_saved();
    assert!(history.undo(&mut world).unwrap());
    assert!(history.can_redo());
    let second = SceneEdit::transform(&world, entity, before, branch).unwrap();
    history.execute(&mut world, second).unwrap();
    assert!(history.is_dirty());
    assert!(!history.can_redo());
    assert!(!history.redo(&mut world).unwrap());
    assert_eq!(world.get::<Transform>(entity), Some(&branch));
}

#[test]
fn history_rejects_conflicts_without_losing_undo_or_redo() {
    let document = document(&[5]);
    let (mut world, _resources) = studio_world_from_document(&document).unwrap();
    let entity = world.query::<&Transform>().next().unwrap().0;
    let mut history = SceneHistory::default();
    let before = Transform::IDENTITY;
    let after = Transform {
        translation: Vec3::X,
        ..before
    };
    let pending = SceneEdit::transform(&world, entity, before, after).unwrap();
    history.execute(&mut world, pending).unwrap();

    let (mut replacement, _resources) = studio_world_from_document(&document).unwrap();
    *replacement.get_mut::<Transform>(entity).unwrap() = after;
    assert_eq!(history.undo(&mut replacement), Err(HistoryError::Conflict));
    assert_eq!(replacement.get::<Transform>(entity), Some(&after));
    assert!(history.can_undo());
    assert!(!history.can_redo());
    assert!(history.undo(&mut world).unwrap());

    let unapplied = Transform {
        translation: Vec3::Y,
        ..before
    };
    let rejected = SceneEdit::transform(&world, entity, before, unapplied).unwrap();
    assert_eq!(
        history.record_applied(&world, rejected),
        Err(HistoryError::Conflict)
    );
    assert!(!history.is_dirty());
    *world.get_mut::<Transform>(entity).unwrap() = unapplied;
    assert_eq!(history.redo(&mut world), Err(HistoryError::Conflict));
    assert!(history.can_redo());
    assert_eq!(world.get::<Transform>(entity), Some(&unapplied));
    *world.get_mut::<Transform>(entity).unwrap() = before;
    assert!(history.redo(&mut world).unwrap());
    assert_eq!(world.get::<Transform>(entity), Some(&after));
}

#[test]
fn history_revision_exhaustion_does_not_apply_a_command() {
    let (mut world, _resources) = studio_world_from_document(&document(&[1])).unwrap();
    let entity = world.query::<&Transform>().next().unwrap().0;
    let mut history = SceneHistory {
        latest_revision: u64::MAX,
        ..Default::default()
    };
    let delete = SceneEdit::delete(&world, entity).unwrap();
    assert_eq!(
        history.execute(&mut world, delete),
        Err(HistoryError::RevisionExhausted)
    );
    assert!(world.is_alive(entity));
    assert!(!history.is_dirty());
    assert!(!history.can_undo());
}
