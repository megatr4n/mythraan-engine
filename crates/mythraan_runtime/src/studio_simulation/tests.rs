use mythraan_math::glam::{Quat, Vec3};
use mythraan_scene::{SceneDocument, SceneObject};

use super::*;
use crate::{STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document};

pub(crate) fn raised_cube() -> (World, Entity, Transform) {
    let transform = Transform {
        translation: Vec3::Y * 2.0,
        rotation: Quat::from_rotation_y(0.4),
        ..Transform::IDENTITY
    };
    let document = SceneDocument::new(
        2,
        vec![SceneObject {
            id: 1,
            name: "Cube".to_owned(),
            transform: transform.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        }],
    )
    .unwrap();
    let (world, _) = studio_world_from_document(&document).unwrap();
    let cube = world.query::<&Transform>().next().unwrap().0;
    (world, cube, transform)
}

#[test]
fn simulation_requires_a_live_flat_renderable_cube() {
    let (mut world, cube, _) = raised_cube();
    assert!(studio_can_simulate(&world, cube));

    let parent = world.spawn().unwrap();
    world.set_parent(cube, Some(parent)).unwrap();
    assert!(!studio_can_simulate(&world, cube));
    world.set_parent(cube, None).unwrap();
    assert!(studio_can_simulate(&world, cube));

    let material = world.remove::<MaterialRef>(cube).unwrap();
    assert!(!studio_can_simulate(&world, cube));
    world.insert(cube, material).unwrap();
    world.get_mut::<Transform>(cube).unwrap().translation.y = 0.1;
    assert!(!studio_can_simulate(&world, cube));
    assert!(world.despawn(cube));
    assert!(!studio_can_simulate(&world, cube));
}
