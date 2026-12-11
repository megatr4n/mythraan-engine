use mythraan_math::glam::Vec3;

use super::*;
use crate::{
    StudioSceneRequest, StudioSceneResponse, studio::props::StudioProps, studio_outliner,
    studio_simulation::tests::raised_cube,
};

#[test]
fn authored_pose_round_trips_without_altering_other_entities() {
    let (mut world, entity, original) = raised_cube();
    let other = world.spawn().unwrap();
    world.insert(other, Transform::IDENTITY).unwrap();
    let saved = AuthoredPose::capture(&world, entity).unwrap();
    let temporary = Transform {
        translation: original.translation - Vec3::Y,
        ..original
    };
    saved.apply(&mut world, temporary).unwrap();
    assert_eq!(world.get::<Transform>(entity), Some(&temporary));
    saved.restore(&mut world);
    assert_eq!(world.get::<Transform>(entity), Some(&original));
    assert_eq!(world.get::<Transform>(other), Some(&Transform::IDENTITY));
}

#[test]
fn authored_pose_never_writes_to_reused_slots_or_another_scene() {
    let (mut world, entity, original) = raised_cube();
    let saved = AuthoredPose::capture(&world, entity).unwrap();
    assert!(world.despawn(entity));
    let reused = world.spawn().unwrap();
    assert_eq!(entity.index(), reused.index());
    world.insert(reused, Transform::IDENTITY).unwrap();
    assert!(saved.apply(&mut world, original).is_err());
    saved.restore(&mut world);
    assert_eq!(world.get::<Transform>(reused), Some(&Transform::IDENTITY));

    let (mut replacement, replacement_cube, _) = raised_cube();
    assert_eq!(replacement_cube, entity);
    let different_pose = Transform {
        translation: Vec3::Y * 3.0,
        ..original
    };
    *replacement.get_mut::<Transform>(replacement_cube).unwrap() = different_pose;
    saved.restore(&mut replacement);
    assert_eq!(
        replacement.get::<Transform>(replacement_cube),
        Some(&different_pose)
    );
}

#[test]
fn studio_simulation_stops_in_midair_and_at_rest_and_restarts_cleanly() {
    let (mut world, entity, original) = raised_cube();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut outliner = studio_outliner(&world);
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected a V1 snapshot");
        };
        document.to_ron().unwrap().into_bytes()
    };
    let before = snapshot(&mut world);
    let mut simulation = Simulation::default();
    assert!(simulation.start(&world, entity, true).is_err());
    assert!(!simulation.active());

    let mut descent = None;
    for frames in [18, 180, 18] {
        simulation.start(&world, entity, false).unwrap();
        assert_eq!(world.get::<Transform>(entity), Some(&original));
        for _ in 0..frames {
            simulation.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let pose = *world.get::<Transform>(entity).unwrap();
        if frames == 18 {
            assert!((0.5..1.65).contains(&pose.translation.y));
            assert_eq!(*descent.get_or_insert(pose), pose);
        } else {
            assert!((pose.translation.y - 0.5).abs() < 0.01);
        }
        simulation.stop(&mut world);
        assert!(!simulation.active());
        assert_eq!(world.get::<Transform>(entity), Some(&original));
        assert_eq!(snapshot(&mut world), before);
    }
}

#[test]
fn studio_simulation_failure_rolls_back_the_preview() {
    let (mut world, entity, original) = raised_cube();
    let mut simulation = Simulation::default();
    simulation.start(&world, entity, false).unwrap();
    simulation
        .advance(&mut world, Duration::from_millis(100))
        .unwrap();
    assert_ne!(world.get::<Transform>(entity), Some(&original));
    simulation
        .0
        .as_mut()
        .unwrap()
        .app
        .world_mut()
        .resources_mut()
        .remove::<FallingCube>();

    assert!(simulation.advance(&mut world, Time::FIXED_STEP).is_err());
    assert!(!simulation.active());
    assert_eq!(world.get::<Transform>(entity), Some(&original));
}
