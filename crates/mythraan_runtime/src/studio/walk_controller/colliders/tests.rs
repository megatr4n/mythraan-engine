use mythraan_math::{
    aabb::Aabb,
    glam::{DVec2, Quat, Vec3},
};
use mythraan_scene::{SceneDocument, SceneObject};

use super::*;
use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio::walk_collision::can_stand,
    studio_edit::DeleteStudioProp, studio_scene::studio_catalog,
};

#[test]
fn walks_against_current_props_after_move_scale_delete_undo_and_reopen() {
    let (mut resources, assets) = studio_catalog([192; 3]);
    let (mesh, material) = (assets.cube, assets.material);
    let other_mesh = resources.insert_mesh(mythraan_render::scene::Mesh::unit_cube());
    let mut world = World::new();
    let mut insert = |position, rotation, imported: bool| {
        let entity = world.spawn().unwrap();
        world
            .insert(
                entity,
                StudioId {
                    local: u64::from(entity.index()) + 1,
                    order: u64::from(entity.index()),
                },
            )
            .unwrap();
        world
            .insert(
                entity,
                crate::studio_edit::StudioName("Collidable prop".into()),
            )
            .unwrap();
        world
            .insert(
                entity,
                Transform {
                    translation: position,
                    rotation,
                    scale: Vec3::ONE,
                },
            )
            .unwrap();
        world.insert(entity, material.clone()).unwrap();
        world
            .insert(
                entity,
                if imported {
                    other_mesh.clone()
                } else {
                    mesh.clone()
                },
            )
            .unwrap();
        if imported {
            world
                .insert(
                    entity,
                    ImportedStudioMesh {
                        id: STUDIO_CUBE_MESH_ID,
                        bounds: Aabb {
                            min: Vec3::splat(-0.5),
                            max: Vec3::splat(0.5),
                        },
                    },
                )
                .unwrap();
        }
        entity
    };
    let builtin = insert(Vec3::Y * 0.5, Quat::IDENTITY, false);
    insert(Vec3::new(3.0, 0.5, 0.0), Quat::IDENTITY, true);
    insert(Vec3::new(6.0, 0.5, 0.0), Quat::from_rotation_x(0.15), false);
    let mirrored = insert(Vec3::new(9.0, 0.5, 0.0), Quat::IDENTITY, false);
    world.get_mut::<Transform>(mirrored).unwrap().scale = Vec3::new(-1.0, 1.0, -1.0);

    let mut colliders = Vec::with_capacity(8);
    world.propagate_transforms().unwrap();
    refresh(&world, &mut colliders);
    assert_eq!(colliders.len(), 1);
    assert!(!can_stand(DVec2::ZERO, &colliders));
    for x in [3.0, 6.0, 9.0] {
        assert!(can_stand(DVec2::X * x, &colliders));
    }
    let transform = world.get_mut::<Transform>(builtin).unwrap();
    transform.translation.x = 12.0;
    transform.scale.x = 3.0;
    world.propagate_transforms().unwrap();
    refresh(&world, &mut colliders);
    assert!(can_stand(DVec2::ZERO, &colliders));
    assert!(!can_stand(DVec2::X * 13.7, &colliders));

    let mut deletion = DeleteStudioProp::new(&world, builtin).unwrap();
    assert!(deletion.apply(&mut world));
    refresh(&world, &mut colliders);
    assert!(colliders.is_empty());
    assert!(deletion.revert(&mut world).is_some());
    world.propagate_transforms().unwrap();
    refresh(&world, &mut colliders);
    assert!(!can_stand(DVec2::X * 13.7, &colliders));

    let document = SceneDocument::new(
        2,
        vec![SceneObject {
            id: 1,
            name: "Replacement wall".to_owned(),
            transform: Transform {
                translation: Vec3::new(-3.0, 0.5, 0.0),
                ..Transform::IDENTITY
            }
            .into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        }],
    )
    .unwrap();
    let (replacement, _) = crate::studio_world_from_document(&document).unwrap();
    refresh(&replacement, &mut colliders);
    assert_eq!(colliders.len(), 1);
    assert_eq!(colliders.capacity(), 8);
    assert!(can_stand(DVec2::X * 13.7, &colliders));
    assert!(!can_stand(DVec2::NEG_X * 3.0, &colliders));
}
