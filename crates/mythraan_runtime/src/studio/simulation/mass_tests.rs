use std::cell::RefCell;

use mythraan_math::glam::{Quat, Vec3};
use mythraan_scene::{SceneDocument, SceneObject, ScenePhysicsMass, ScenePhysicsRole};

use super::*;
use crate::{
    PreviewMass, STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioSceneRequest,
    StudioSceneResponse, studio::props::StudioProps, studio_outliner, studio_world_from_document,
};

#[test]
fn preview_mass_routes_through_groups_and_lifts_and_stop_restores_the_scene() {
    compare_impact_masses(false);
}

#[test]
fn authored_mass_routes_through_groups_and_lifts_and_takes_precedence() {
    compare_impact_masses(true);
}

fn compare_impact_masses(use_authored_mass: bool) {
    let authored = [
        Transform {
            translation: Vec3::new(-6.0, 0.75, 0.0),
            scale: Vec3::new(2.0, 0.2, 2.0),
            ..Transform::IDENTITY
        },
        Transform {
            translation: Vec3::new(0.0, 1.8, 0.0),
            rotation: Quat::from_rotation_z(-0.55),
            scale: Vec3::new(0.55, 2.1, 0.55),
        },
        Transform {
            translation: Vec3::new(1.2, 0.375, 0.0),
            scale: Vec3::splat(0.75),
            ..Transform::IDENTITY
        },
    ];
    let objects = authored
        .into_iter()
        .zip([(1, "Lift"), (2, "Pillar"), (3, "Cube")])
        .map(|(pose, (id, name))| SceneObject {
            id,
            name: name.into(),
            transform: pose.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        })
        .collect();
    let document = SceneDocument::new(4, objects)
        .unwrap()
        .with_physics_roles([
            (1, ScenePhysicsRole::Lift),
            (2, ScenePhysicsRole::Dynamic),
            (3, ScenePhysicsRole::Dynamic),
        ])
        .unwrap();
    let (mut world, _resources) = studio_world_from_document(&document).unwrap();
    let mut outliner = studio_outliner(&world);
    let [lift, pillar, cube] = [0, 1, 2].map(|index| outliner[index].0);
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected an authored snapshot");
        };
        document.to_ron().unwrap()
    };
    let roles = [
        (cube, BoxMotion::Dynamic),
        (lift, BoxMotion::Static),
        (pillar, BoxMotion::Dynamic),
    ];
    let mut preview = Simulation::default();
    for lift_slot in [None, Some(lift)] {
        let mut run = |kilograms, ticks| {
            if use_authored_mass {
                world
                    .insert(cube, ScenePhysicsMass::new(kilograms).unwrap())
                    .unwrap();
            }
            let before = snapshot(&mut world);
            let requested = RefCell::new(Vec::new());
            preview
                .start_preview(
                    &world,
                    roles,
                    lift_slot,
                    false,
                    |_| PreviewSurface::default(),
                    |entity| {
                        requested.borrow_mut().push(entity);
                        (entity == cube).then(|| {
                            PreviewMass::new(if use_authored_mass { 1.0 } else { kilograms })
                                .unwrap()
                        })
                    },
                )
                .unwrap();
            let requested = requested.into_inner();
            if use_authored_mass {
                assert_eq!(requested, [pillar]);
            } else {
                assert_eq!(requested, [pillar, cube]);
            }
            preview
                .control(&mut world, StudioPreviewControl::Pause, Duration::ZERO)
                .unwrap();
            let trace: Vec<_> = (0..ticks)
                .map(|_| {
                    preview
                        .control(&mut world, StudioPreviewControl::Step, Duration::ZERO)
                        .unwrap();
                    *world.get::<Transform>(cube).unwrap()
                })
                .collect();
            assert!(trace.last().unwrap().translation.x > authored[2].translation.x);
            preview.stop(&mut world);
            assert_eq!(
                [lift, pillar, cube].map(|entity| *world.get::<Transform>(entity).unwrap()),
                authored
            );
            assert_eq!(snapshot(&mut world), before);
            trace
        };
        let during = run(0.125, 46);
        let light = run(0.125, 75);
        let heavy = run(2.0, 75);
        assert_eq!(during, light[..46]);
        assert_eq!(run(0.125, 75), light);
        let gap = light[74].translation.x - heavy[74].translation.x;
        assert!(gap >= 0.020, "lift {lift_slot:?}, displacement gap {gap}");
    }
}

#[test]
fn rejected_explicit_mass_leaves_the_named_prop_ready_to_retry() {
    let authored = Transform {
        translation: Vec3::Y,
        scale: Vec3::new(8.0e18, 3.5e-10, 3.5e-10),
        ..Transform::IDENTITY
    };
    let document = SceneDocument::new(
        2,
        vec![SceneObject {
            id: 1,
            name: "Wide Wall".into(),
            transform: authored.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        }],
    )
    .unwrap();
    let (mut world, _resources) = studio_world_from_document(&document).unwrap();
    let entity = studio_outliner(&world)[0].0;
    let roles = [(entity, BoxMotion::Dynamic)];
    let mut preview = Simulation::default();
    assert!(matches!(
        preview.start_preview(
            &world,
            roles,
            None,
            false,
            |_| PreviewSurface::default(),
            |_| PreviewMass::new(100.0),
        ),
        Err(SimulationError::Selection { prop, reason: StudioSimulationUnavailable::InvalidTransform })
            if prop == "Wide Wall"
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(entity), Some(&authored));
    let mass = ScenePhysicsMass::new(100.0).unwrap();
    world.insert(entity, mass).unwrap();
    assert!(matches!(
        preview.start(&world, roles, false),
        Err(SimulationError::Selection { prop, reason: StudioSimulationUnavailable::InvalidTransform })
            if prop == "Wide Wall"
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<ScenePhysicsMass>(entity), Some(&mass));
    assert_eq!(world.remove::<ScenePhysicsMass>(entity), Some(mass));
    preview.start(&world, roles, false).unwrap();
    preview.stop(&mut world);
    assert_eq!(world.get::<Transform>(entity), Some(&authored));
}
