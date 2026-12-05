use super::*;
use mythraan_math::{glam::Vec3, transform::Transform};
use mythraan_runtime::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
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
