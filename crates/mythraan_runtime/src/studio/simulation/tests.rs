use mythraan_math::glam::Vec3;

use super::*;
use crate::{
    StudioSceneRequest, StudioSceneResponse,
    studio::props::StudioProps,
    studio_outliner,
    studio_simulation::tests::{raised_cube, raised_prop, tilted_props},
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
fn authored_pose_restores_each_tilt_and_nonuniform_scale() {
    for transform in tilted_props() {
        let (mut world, entity, original) = raised_prop(transform);
        let saved = AuthoredPose::capture(&world, entity).unwrap();
        saved.apply(&mut world, Transform::IDENTITY).unwrap();
        saved.restore(&mut world);
        assert_eq!(world.get::<Transform>(entity), Some(&original));
    }
}

#[test]
fn tilted_prop_sessions_restore_the_authored_document_on_each_stop() {
    for transform in tilted_props() {
        let (mut world, entity, authored) = raised_prop(transform);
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
        let original = snapshot(&mut world);
        let mut simulation = Simulation::default();
        let mut early_pose = None;
        for ticks in [18, 240, 18] {
            simulation.start(&world, entity, false).unwrap();
            for _ in 0..ticks {
                simulation.advance(&mut world, Time::FIXED_STEP).unwrap();
            }
            let pose = *world.get::<Transform>(entity).unwrap();
            assert!(pose.translation.y < authored.translation.y - 0.15);
            assert_eq!(pose.scale, authored.scale);
            if ticks == 18 {
                assert_eq!(*early_pose.get_or_insert(pose), pose);
            } else {
                assert!(pose.translation.y < early_pose.unwrap().translation.y);
            }
            simulation.stop(&mut world);
            assert_eq!(world.get::<Transform>(entity), Some(&authored));
            assert_eq!(snapshot(&mut world), original);
        }

        world.get_mut::<Transform>(entity).unwrap().translation.y = 0.0;
        let invalid = snapshot(&mut world);
        assert!(matches!(
            simulation.start(&world, entity, false),
            Err(SimulationError::Selection(
                StudioSimulationUnavailable::BelowFloor
            ))
        ));
        assert!(!simulation.active());
        assert_eq!(snapshot(&mut world), invalid);
    }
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
        .remove::<FallingBox>();

    assert!(simulation.advance(&mut world, Time::FIXED_STEP).is_err());
    assert!(!simulation.active());
    assert_eq!(world.get::<Transform>(entity), Some(&original));
}
