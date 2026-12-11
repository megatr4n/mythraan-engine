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
    raised_prop(transform)
}

pub(crate) fn raised_prop(transform: Transform) -> (World, Entity, Transform) {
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

pub(crate) fn tilted_props() -> [Transform; 3] {
    [
        (Vec3::ONE, Quat::from_rotation_x(0.38)),
        (
            Vec3::new(1.8, 1.4, 0.3),
            Quat::from_rotation_z(0.35) * Quat::from_rotation_x(0.28),
        ),
        (Vec3::new(0.55, 2.1, 0.55), Quat::from_rotation_z(0.48)),
    ]
    .map(|(scale, rotation)| Transform {
        translation: Vec3::Y * 2.5,
        rotation,
        scale,
    })
}

#[test]
fn simulation_validates_all_tilted_props_and_reports_floor_overlap() {
    for transform in tilted_props() {
        let (mut world, entity, _) = raised_prop(transform);
        assert!(studio_can_simulate(&world, entity));
        world.get_mut::<Transform>(entity).unwrap().translation.y = 0.0;
        assert!(!studio_can_simulate(&world, entity));
        assert_eq!(
            validate_studio_simulation(&world, entity),
            Err(StudioSimulationUnavailable::BelowFloor)
        );
    }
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

#[test]
fn fitted_import_corners_match_the_placed_local_bounds() {
    use mythraan_math::aabb::Aabb;

    let bounds = Aabb {
        min: Vec3::new(1.2, 0.1, -1.25),
        max: Vec3::new(3.8, 0.3, 0.75),
    };
    for x_scale in [1.25, -1.25] {
        let root = Transform {
            translation: Vec3::new(-1.0, 0.95, 2.3),
            rotation: Quat::from_rotation_y(0.35) * Quat::from_rotation_z(0.13),
            scale: Vec3::new(x_scale, 0.5, 0.9),
        };
        let fitted = imported_collider_pose(bounds, root).unwrap();
        let shape = BoxMotion::Static.cuboid(fitted).unwrap();
        assert_eq!(shape.rotation, root.rotation);
        let local_half_extents = (bounds.max - bounds.min) * 0.5;
        assert!(
            shape
                .half_extents
                .abs_diff_eq(root.scale.abs() * local_half_extents, 1e-6)
        );
        assert!(!shape.center.abs_diff_eq(root.translation, 0.1));
        for vertex in 0..8 {
            let select = |bit, low, high| if vertex & bit == 0 { low } else { high };
            let local = Vec3::new(
                select(1, bounds.min.x, bounds.max.x),
                select(2, bounds.min.y, bounds.max.y),
                select(4, bounds.min.z, bounds.max.z),
            );
            let sign = |bit| select(bit, -1.0, 1.0);
            let corner = shape.center
                + shape.rotation
                    * (shape.half_extents
                        * Vec3::new(sign(1) * x_scale.signum(), sign(2), sign(4)));
            let expected = root.to_matrix().transform_point3(local);
            assert!(
                corner.abs_diff_eq(expected, 1e-5),
                "{corner:?} != {expected:?}"
            );
        }
    }
}

#[test]
fn fitted_import_rejects_flat_inverted_and_unrepresentable_geometry() {
    use mythraan_math::aabb::Aabb;

    let solid = Aabb {
        min: -Vec3::ONE,
        max: Vec3::new(1.0, -0.99, 1.0),
    };
    assert!(imported_collider_pose(solid, Transform::IDENTITY).is_ok());
    for bounds in [
        Aabb {
            max: Vec3::new(1.0, -1.0, 1.0),
            ..solid
        },
        Aabb {
            min: Vec3::ONE,
            ..solid
        },
        Aabb {
            max: Vec3::splat(f32::INFINITY),
            ..solid
        },
        Aabb {
            min: Vec3::splat(-f32::MAX),
            max: Vec3::splat(f32::MAX),
        },
    ] {
        assert_eq!(
            imported_collider_pose(bounds, Transform::IDENTITY),
            Err(StudioSimulationUnavailable::InvalidTransform)
        );
    }
    for root in [
        Transform {
            scale: Vec3::new(1.0, 0.0, 1.0),
            ..Transform::IDENTITY
        },
        Transform {
            rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 2.0),
            ..Transform::IDENTITY
        },
        Transform {
            translation: Vec3::splat(f32::NAN),
            ..Transform::IDENTITY
        },
        Transform {
            scale: Vec3::splat(f32::MAX),
            ..Transform::IDENTITY
        },
    ] {
        assert_eq!(
            imported_collider_pose(solid, root),
            Err(StudioSimulationUnavailable::InvalidTransform)
        );
    }
}
