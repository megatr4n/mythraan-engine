use mythraan_math::glam::Vec3;

use super::*;
use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioSceneRequest, StudioSceneResponse,
    studio::props::StudioProps,
    studio_outliner,
    studio_simulation::tests::{raised_cube, raised_prop, tilted_props},
    studio_world_from_document,
};
use mythraan_scene::{SceneDocument, SceneObject};

fn dynamic(entities: &[Entity]) -> impl Iterator<Item = (Entity, BoxMotion)> {
    entities.iter().map(|&entity| (entity, BoxMotion::Dynamic))
}

fn stacked_cubes() -> (World, [Entity; 3], [Transform; 3]) {
    let poses = [
        Transform {
            translation: Vec3::Y * 0.5,
            ..Transform::IDENTITY
        },
        Transform {
            translation: Vec3::Y * 2.5,
            ..Transform::IDENTITY
        },
        Transform {
            translation: Vec3::new(4.0, 2.0, 0.0),
            ..Transform::IDENTITY
        },
    ];
    let objects = [
        (4, "Upper", poses[1]),
        (1, "Base", poses[0]),
        (8, "Observer", poses[2]),
    ]
    .into_iter()
    .map(|(id, name, transform)| SceneObject {
        id,
        name: name.into(),
        transform: transform.into(),
        mesh: STUDIO_CUBE_MESH_ID,
        material: STUDIO_NEUTRAL_MATERIAL_ID,
    })
    .collect();
    let (world, _) = studio_world_from_document(&SceneDocument::new(9, objects).unwrap()).unwrap();
    let outliner = studio_outliner(&world);
    let ids = ["Base", "Upper", "Observer"]
        .map(|name| outliner.iter().find(|(_, label)| label == name).unwrap().0);
    (world, ids, poses)
}

#[test]
fn group_captures_unique_targets_in_scene_id_order() {
    let (world, [base, upper, _], poses) = stacked_cubes();
    let captured = capture_group(&world, dynamic(&[upper, base, upper])).unwrap();
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[0].entity, base);
    assert_eq!(captured[1].entity, upper);
    assert_eq!(captured[0].transform, poses[0]);
    assert_eq!(captured[1].transform, poses[1]);
}

#[test]
fn group_snapshots_never_restore_into_a_replacement_scene() {
    let (world, [base, upper, _], _) = stacked_cubes();
    let captured = capture_group(&world, dynamic(&[base, upper])).unwrap();
    let (mut replacement, ids, _) = stacked_cubes();
    for entity in ids {
        *replacement.get_mut::<Transform>(entity).unwrap() = Transform::IDENTITY;
    }
    for snapshot in &captured {
        snapshot.restore(&mut replacement);
    }
    assert_eq!(
        ids.map(|entity| *replacement.get::<Transform>(entity).unwrap()),
        [Transform::IDENTITY; 3]
    );
}

#[test]
fn fixed_platform_sessions_restore_v1_and_report_a_named_overlap() {
    use mythraan_physics::BoxMotion::{Dynamic, Static};

    let (mut world, ids @ [base, upper, _], mut authored) = stacked_cubes();
    authored[0].translation.y = 1.0;
    authored[0].scale = Vec3::new(2.6, 0.2, 2.0);
    *world.get_mut::<Transform>(base).unwrap() = authored[0];
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut outliner = studio_outliner(&world);
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected a V1 snapshot");
        };
        document.to_ron().unwrap()
    };
    let original = snapshot(&mut world);
    let mut preview = Simulation::default();
    let mut early = None;
    for ticks in [18, 240, 18] {
        preview
            .start(&world, [(upper, Dynamic), (base, Static)], false)
            .unwrap();
        for _ in 0..ticks {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let falling = *world.get::<Transform>(upper).unwrap();
        if ticks == 18 {
            assert!(falling.translation.y < authored[1].translation.y - 0.15);
            assert_eq!(*early.get_or_insert(falling), falling);
        } else {
            assert!((falling.translation.y - 1.6).abs() < 0.01);
        }
        assert_eq!(world.get::<Transform>(base), Some(&authored[0]));
        preview.stop(&mut world);
        assert_eq!(ids.map(|id| *world.get::<Transform>(id).unwrap()), authored);
        assert_eq!(snapshot(&mut world), original);
    }

    world.get_mut::<Transform>(upper).unwrap().translation.y = 1.45;
    let overlap = snapshot(&mut world);
    let error = preview
        .start(&world, [(upper, Dynamic), (base, Static)], false)
        .unwrap_err();
    assert!(
        matches!(&error, SimulationError::Overlap { first, second }
            if (first == "Base" && second == "Upper") || (first == "Upper" && second == "Base")),
        "{error}"
    );
    assert!(!preview.active());
    assert_eq!(snapshot(&mut world), overlap);
}

#[test]
fn removing_a_fixed_target_rolls_back_the_dynamic_preview() {
    use mythraan_physics::BoxMotion::{Dynamic, Static};

    let (mut world, [base, upper, observer], poses) = stacked_cubes();
    let mut preview = Simulation::default();
    preview
        .start(&world, [(upper, Dynamic), (base, Static)], false)
        .unwrap();
    preview
        .advance(&mut world, Duration::from_millis(100))
        .unwrap();
    assert_ne!(world.get::<Transform>(upper), Some(&poses[1]));
    assert!(world.despawn(base));
    let reused = world.spawn().unwrap();
    assert_eq!(base.index(), reused.index());
    world.insert(reused, Transform::IDENTITY).unwrap();
    assert!(matches!(
        preview.advance(&mut world, Time::FIXED_STEP),
        Err(SimulationError::StaleTarget)
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(reused), Some(&Transform::IDENTITY));
    assert_eq!(world.get::<Transform>(upper), Some(&poses[1]));
    assert_eq!(world.get::<Transform>(observer), Some(&poses[2]));
}

fn lift_fixture() -> (World, [Entity; 3], [Transform; 3]) {
    let (mut world, ids, mut authored) = stacked_cubes();
    authored[0].translation.y = 1.0;
    authored[0].scale = Vec3::new(2.6, 0.2, 2.0);
    *world.get_mut::<Transform>(ids[0]).unwrap() = authored[0];
    (world, ids, authored)
}

#[test]
fn collider_roster_tracks_rendered_lift_poses_and_clears_on_stop() {
    let (mut world, [lift, cube, observer], authored) = lift_fixture();
    let roles = [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Static)];
    let mut preview = Simulation::default();
    let mut replay = None;
    for ticks in [180, 300, 180] {
        preview.start_lift(&world, roles, lift, false).unwrap();
        for _ in 0..ticks {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let colliders = preview.colliders(&world).unwrap();
        assert_eq!(colliders.len(), 2);
        let [platform, rider] = [colliders[0], colliders[1]];
        assert_eq!(platform.entity, lift);
        assert_eq!(platform.role, StudioColliderRole::Lift);
        assert_eq!(rider.entity, cube);
        assert_eq!(rider.role, StudioColliderRole::Dynamic);
        assert!(!colliders.iter().any(|collider| collider.entity == observer));
        for collider in &colliders {
            let rendered = world.get::<Transform>(collider.entity).unwrap();
            assert_eq!(collider.shape.center, rendered.translation);
            assert_eq!(collider.shape.rotation, rendered.rotation);
            assert_eq!(collider.shape.half_extents, rendered.scale * 0.5);
        }
        assert!(platform.shape.center.y > authored[0].translation.y + 0.4);
        if ticks == 180 {
            assert_eq!(*replay.get_or_insert_with(|| colliders.clone()), colliders);
        }

        preview.stop(&mut world);
        assert!(preview.colliders(&world).is_none());
        for (entity, role, original) in [
            (lift, StudioColliderRole::Lift, authored[0]),
            (cube, StudioColliderRole::Dynamic, authored[1]),
        ] {
            let edit = StudioCollider::authored(&world, entity, role).unwrap();
            assert_eq!(edit.shape.center, original.translation);
            assert_eq!(edit.shape.rotation, original.rotation);
        }
    }
}

#[test]
fn collider_roster_omits_reused_slots_and_rejected_previews() {
    let (mut world, [lift, cube, _], _) = lift_fixture();
    let roles = [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Static)];
    world.get_mut::<Transform>(cube).unwrap().translation.y = 1.15;
    let mut preview = Simulation::default();
    assert!(preview.start_lift(&world, roles, lift, false).is_err());
    assert!(preview.colliders(&world).is_none());
    world.get_mut::<Transform>(cube).unwrap().translation.y = 2.5;
    preview.start_lift(&world, roles, lift, false).unwrap();
    assert!(world.despawn(lift));
    let replacement = world.spawn().unwrap();
    assert_eq!(replacement.index(), lift.index());
    world.insert(replacement, Transform::IDENTITY).unwrap();
    assert_eq!(preview.colliders(&world).unwrap()[0].entity, cube);
    assert!(preview.advance(&mut world, Time::FIXED_STEP).is_err());
    assert!(preview.colliders(&world).is_none());
    assert!(StudioCollider::authored(&world, replacement, StudioColliderRole::Lift).is_none());
}

#[test]
fn reading_colliders_does_not_change_the_fixed_step_result() {
    let simulate = |read| {
        let (mut world, [lift, cube, _], _) = lift_fixture();
        let roles = [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Static)];
        let mut preview = Simulation::default();
        preview.start_lift(&world, roles, lift, false).unwrap();
        for _ in 0..300 {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
            if read {
                assert_eq!(preview.colliders(&world).unwrap().len(), 2);
            }
        }
        [lift, cube].map(|entity| *world.get::<Transform>(entity).unwrap())
    };
    assert_eq!(simulate(true), simulate(false));
}

#[test]
fn lift_preview_replays_and_restores_both_poses_and_v1() {
    let (mut world, ids @ [lift, cube, _], authored) = lift_fixture();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut outliner = studio_outliner(&world);
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected a V1 snapshot");
        };
        document.to_ron().unwrap()
    };
    let original = snapshot(&mut world);
    let mut preview = Simulation::default();
    let mut during_rise = None;
    let roles = [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Static)];
    for ticks in [180, 300, 180] {
        preview.start_lift(&world, roles, lift, false).unwrap();
        assert_eq!(ids.map(|id| *world.get::<Transform>(id).unwrap()), authored);
        for _ in 0..ticks {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let poses = [lift, cube].map(|entity| *world.get::<Transform>(entity).unwrap());
        if ticks == 180 {
            assert!((1.45..1.55).contains(&poses[0].translation.y));
            assert_eq!(*during_rise.get_or_insert(poses), poses);
        } else {
            assert_eq!(poses[0].translation.y, 2.0);
        }
        assert!((poses[1].translation.y - poses[0].translation.y - 0.6).abs() < 0.01);
        preview.stop(&mut world);
        assert!(!preview.active());
        assert_eq!(ids.map(|id| *world.get::<Transform>(id).unwrap()), authored);
        assert_eq!(snapshot(&mut world), original);
    }

    world.get_mut::<Transform>(cube).unwrap().translation.y = 1.4;
    let overlap = snapshot(&mut world);
    let error = preview.start_lift(&world, roles, lift, false).unwrap_err();
    assert!(
        matches!(&error, SimulationError::Overlap { first, second }
            if (first == "Base" && second == "Upper") || (first == "Upper" && second == "Base")),
        "{error}"
    );
    assert!(!preview.active());
    assert_eq!(snapshot(&mut world), overlap);
}

#[test]
fn removed_lift_rolls_back_without_restoring_to_reused_slot() {
    let (mut world, [lift, cube, _], authored) = lift_fixture();
    let mut preview = Simulation::default();
    preview
        .start_lift(
            &world,
            [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Static)],
            lift,
            false,
        )
        .unwrap();
    for _ in 0..180 {
        preview.advance(&mut world, Time::FIXED_STEP).unwrap();
    }
    assert_ne!(world.get::<Transform>(cube), Some(&authored[1]));
    assert!(world.despawn(lift));
    let reused = world.spawn().unwrap();
    assert_eq!(lift.index(), reused.index());
    world.insert(reused, Transform::IDENTITY).unwrap();
    assert!(matches!(
        preview.advance(&mut world, Time::FIXED_STEP),
        Err(SimulationError::StaleTarget)
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(cube), Some(&authored[1]));
    assert_eq!(world.get::<Transform>(reused), Some(&Transform::IDENTITY));
}

#[test]
fn lift_slot_uses_sorted_targets_and_rejects_the_wrong_role() {
    let (world, [lift, cube, _], _) = lift_fixture();
    let mut preview = Simulation::default();
    let wrong = [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Dynamic)];
    assert!(matches!(
        preview.start_lift(&world, wrong, lift, false),
        Err(SimulationError::InvalidLift(name)) if name == "Base"
    ));
    assert!(!preview.active());
    let group = capture_group(
        &world,
        [(cube, BoxMotion::Dynamic), (lift, BoxMotion::Static)],
    )
    .unwrap();
    assert_eq!(lift_slot(&world, &group, lift).unwrap(), 0);
    assert!(matches!(
        lift_slot(&world, &group, cube),
        Err(SimulationError::InvalidLift(_))
    ));
}

#[test]
fn mixed_roles_for_the_same_target_are_rejected() {
    use mythraan_physics::BoxMotion::{Dynamic, Static};

    let (world, [base, ..], _) = stacked_cubes();
    for roles in [[Dynamic, Static], [Static, Dynamic]] {
        let mut preview = Simulation::default();
        let error = preview
            .start(&world, roles.map(|role| (base, role)), false)
            .unwrap_err();
        assert!(error.to_string().contains("Base"));
        assert!(error.to_string().contains("conflicting simulation roles"));
        assert!(!preview.active());
    }
}

#[test]
fn group_stop_replays_and_restores_all_authored_poses_and_v1_bytes() {
    let (mut world, ids @ [base, upper, observer], poses) = stacked_cubes();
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
    let mut early = None;
    for (members, ticks) in [
        ([upper, base], 18),
        ([base, upper], 240),
        ([base, upper], 18),
    ] {
        simulation.start(&world, dynamic(&members), false).unwrap();
        for _ in 0..ticks {
            simulation.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let at_tick = [base, upper].map(|id| *world.get::<Transform>(id).unwrap());
        if ticks == 18 {
            assert!(at_tick[1].translation.y < 2.35);
            assert_eq!(*early.get_or_insert(at_tick), at_tick);
        } else {
            assert!((at_tick[1].translation.y - 1.5).abs() < 0.01);
        }
        assert_eq!(world.get::<Transform>(observer), Some(&poses[2]));
        simulation.stop(&mut world);
        assert_eq!(ids.map(|id| *world.get::<Transform>(id).unwrap()), poses);
        assert_eq!(snapshot(&mut world), before);
    }

    world.get_mut::<Transform>(upper).unwrap().translation.y = 1.25;
    let overlap = snapshot(&mut world);
    let error = simulation
        .start(&world, dynamic(&[base, upper]), false)
        .unwrap_err();
    assert!(error.to_string().contains("Base") && error.to_string().contains("Upper"));
    assert!(!simulation.active());
    assert_eq!(snapshot(&mut world), overlap);
    world.get_mut::<Transform>(upper).unwrap().translation.y = 0.25;
    let invalid = snapshot(&mut world);
    let error = simulation
        .start(&world, dynamic(&[base, upper]), false)
        .unwrap_err();
    assert!(error.to_string().contains("Upper") && error.to_string().contains("floor"));
    assert!(!simulation.active());
    assert_eq!(snapshot(&mut world), invalid);
}

#[test]
fn stale_group_participant_rolls_back_only_the_live_originals() {
    let (mut world, [base, upper, observer], poses) = stacked_cubes();
    let mut simulation = Simulation::default();
    simulation
        .start(&world, dynamic(&[base, upper]), false)
        .unwrap();
    simulation
        .advance(&mut world, Duration::from_millis(100))
        .unwrap();
    assert_ne!(world.get::<Transform>(upper), Some(&poses[1]));
    assert!(world.despawn(base));
    let reused = world.spawn().unwrap();
    assert_eq!(base.index(), reused.index());
    world.insert(reused, Transform::IDENTITY).unwrap();
    assert!(simulation.advance(&mut world, Time::FIXED_STEP).is_err());
    assert!(!simulation.active());
    assert_eq!(world.get::<Transform>(reused), Some(&Transform::IDENTITY));
    assert_eq!(world.get::<Transform>(upper), Some(&poses[1]));
    assert_eq!(world.get::<Transform>(observer), Some(&poses[2]));
}

#[test]
fn authored_pose_round_trips_without_altering_other_entities() {
    let (mut world, entity, original) = raised_cube();
    let other = world.spawn().unwrap();
    world.insert(other, Transform::IDENTITY).unwrap();
    let saved = AuthoredPose::capture(&world, entity, BoxMotion::Dynamic).unwrap();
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
    let saved = AuthoredPose::capture(&world, entity, BoxMotion::Dynamic).unwrap();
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
        let saved = AuthoredPose::capture(&world, entity, BoxMotion::Dynamic).unwrap();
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
            simulation.start(&world, dynamic(&[entity]), false).unwrap();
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
            simulation.start(&world, dynamic(&[entity]), false),
            Err(SimulationError::Selection {
                reason: StudioSimulationUnavailable::BelowFloor,
                ..
            })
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
    assert!(simulation.start(&world, dynamic(&[entity]), true).is_err());
    assert!(!simulation.active());

    let mut descent = None;
    for frames in [18, 180, 18] {
        simulation.start(&world, dynamic(&[entity]), false).unwrap();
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
    let (mut world, ids @ [base, upper, _], poses) = stacked_cubes();
    let mut simulation = Simulation::default();
    simulation
        .start(&world, dynamic(&[base, upper]), false)
        .unwrap();
    simulation
        .advance(&mut world, Duration::from_millis(100))
        .unwrap();
    assert_ne!(world.get::<Transform>(upper), Some(&poses[1]));
    simulation
        .0
        .as_mut()
        .unwrap()
        .app
        .world_mut()
        .resources_mut()
        .remove::<FallingBoxes>();

    assert!(simulation.advance(&mut world, Time::FIXED_STEP).is_err());
    assert!(!simulation.active());
    assert_eq!(
        ids.map(|entity| *world.get::<Transform>(entity).unwrap()),
        poses
    );
}

#[test]
fn lift_restores_both_movers_if_physics_state_is_lost() {
    let (mut world, ids @ [lift, cube, _], authored) = lift_fixture();
    let mut preview = Simulation::default();
    preview
        .start_lift(
            &world,
            [(lift, BoxMotion::Static), (cube, BoxMotion::Dynamic)],
            lift,
            false,
        )
        .unwrap();
    for _ in 0..180 {
        preview.advance(&mut world, Time::FIXED_STEP).unwrap();
    }
    assert_ne!(world.get::<Transform>(lift), Some(&authored[0]));
    assert_ne!(world.get::<Transform>(cube), Some(&authored[1]));
    preview
        .0
        .as_mut()
        .unwrap()
        .app
        .world_mut()
        .resources_mut()
        .remove::<FallingBoxes>();
    assert!(matches!(
        preview.advance(&mut world, Time::FIXED_STEP),
        Err(SimulationError::MissingState)
    ));
    assert!(!preview.active());
    assert_eq!(ids.map(|id| *world.get::<Transform>(id).unwrap()), authored);
}

#[test]
fn manual_lift_step_moves_both_bodies_at_the_same_tick_as_the_automatic_schedule() {
    use crate::StudioPreviewControl::{Pause, Step};

    let sample = |step_manually| {
        let (mut world, [lift, cube, _], _) = lift_fixture();
        let mut preview = Simulation::default();
        preview
            .start_lift(
                &world,
                [(lift, BoxMotion::Static), (cube, BoxMotion::Dynamic)],
                lift,
                false,
            )
            .unwrap();
        for _ in 0..180 {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let previous = [lift, cube].map(|e| world.get::<Transform>(e).unwrap().translation.y);
        let bodies = if step_manually {
            preview.control(&mut world, Pause, Duration::ZERO).unwrap();
            preview.control(&mut world, Step, Duration::ZERO).unwrap();
            [lift, cube].map(|e| *world.get::<Transform>(e).unwrap())
        } else {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
            let session = preview.0.as_ref().unwrap();
            let solver = session
                .app
                .world()
                .resources()
                .get::<FallingBoxes>()
                .unwrap();
            [solver.pose(0, 1.0).unwrap(), solver.pose(1, 1.0).unwrap()]
        };
        let ticks = preview
            .0
            .as_ref()
            .unwrap()
            .app
            .world()
            .resources()
            .get::<Time>()
            .unwrap()
            .fixed_ticks();
        assert_eq!(ticks, 181);
        assert!(bodies[0].translation.y > previous[0]);
        assert!(bodies[1].translation.y > previous[1]);
        bodies
    };
    assert_eq!(sample(true), sample(false));
}

#[test]
fn restitution_follows_dynamic_entities_in_reordered_groups_and_lifts() {
    use std::cell::RefCell;

    use crate::Restitution;

    let (mut world, [platform, cube, observer], mut authored) = lift_fixture();
    authored[1].translation.y = 2.70;
    *world.get_mut::<Transform>(cube).unwrap() = authored[1];
    let roles = [
        (observer, BoxMotion::Dynamic),
        (cube, BoxMotion::Dynamic),
        (platform, BoxMotion::Static),
    ];
    let mut preview = Simulation::default();
    for lift in [None, Some(platform)] {
        let requested = RefCell::new(Vec::new());
        preview
            .start_preview(&world, roles, lift, false, |entity| {
                requested.borrow_mut().push(entity);
                PreviewSurface {
                    restitution: Restitution::new(if entity == cube { 0.6 } else { 0.0 }).unwrap(),
                    ..PreviewSurface::default()
                }
            })
            .unwrap();
        assert_eq!(requested.into_inner(), [cube, observer]);

        let mut contact = false;
        let mut peak = 0.0_f32;
        for _ in 0..108 {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
            let pose = world.get::<Transform>(cube).unwrap();
            let radius = (pose.rotation.conjugate() * Vec3::Y)
                .abs()
                .dot(pose.scale * 0.5);
            let clearance = pose.translation.y - radius - 1.10;
            contact |= clearance <= 0.01;
            if contact {
                peak = peak.max(clearance);
            }
        }
        assert!(
            contact && peak >= 0.15,
            "cube peak with lift {lift:?}: {peak}"
        );
        let other = world.get::<Transform>(observer).unwrap();
        assert!((other.translation.y - 0.5).abs() < 0.01);
        preview.stop(&mut world);
        assert_eq!(
            [platform, cube, observer].map(|entity| *world.get::<Transform>(entity).unwrap()),
            authored
        );
    }
}

#[test]
fn ramp_preview_replays_and_stop_restores_the_authored_v2_scene() {
    use crate::{
        Friction,
        StudioPreviewControl::{Pause, Step},
    };
    use mythraan_math::glam::Quat;
    use mythraan_scene::ScenePhysicsRole;

    let rotation = Quat::from_rotation_z(25.0_f32.to_radians());
    let normal = rotation * Vec3::Y;
    let downhill = rotation * Vec3::NEG_X;
    let ramp = Transform {
        translation: Vec3::Y * 3.2,
        rotation,
        scale: Vec3::new(12.0, 0.2, 3.0),
    };
    let cube = Transform {
        translation: ramp.translation + normal * 0.72,
        rotation,
        scale: Vec3::ONE,
    };
    let objects = [(1, "Ramp", ramp), (2, "Sliding Cube", cube)]
        .into_iter()
        .map(|(id, name, transform)| SceneObject {
            id,
            name: name.into(),
            transform: transform.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        })
        .collect();
    let document = SceneDocument::new(3, objects).unwrap();
    let (mut world, _) = studio_world_from_document(&document).unwrap();
    let mut outliner = studio_outliner(&world);
    let [ramp_id, cube_id] = ["Ramp", "Sliding Cube"]
        .map(|name| outliner.iter().find(|(_, label)| label == name).unwrap().0);
    world.insert(ramp_id, ScenePhysicsRole::Static).unwrap();
    world.insert(cube_id, ScenePhysicsRole::Dynamic).unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected a physics scene snapshot");
        };
        assert_eq!(document.format_version(), 2);
        document.to_ron().unwrap()
    };
    let before = snapshot(&mut world);
    let roles = [(cube_id, BoxMotion::Dynamic), (ramp_id, BoxMotion::Static)];
    let top = ramp.translation + normal * 0.1;
    let mut preview = Simulation::default();
    let mut first_slide = None;
    for coefficient in [0.0, 0.8, 0.0] {
        preview
            .start_preview(&world, roles, None, false, |entity| {
                assert_eq!(entity, cube_id);
                PreviewSurface {
                    friction: Friction::new(coefficient).unwrap(),
                    ..PreviewSurface::default()
                }
            })
            .unwrap();
        preview.control(&mut world, Pause, Duration::ZERO).unwrap();
        let mut step = || {
            preview.control(&mut world, Step, Duration::ZERO).unwrap();
            *world.get::<Transform>(cube_id).unwrap()
        };
        let contact = (0..45)
            .find_map(|_| {
                let pose = step();
                let radius = (pose.rotation.conjugate() * normal)
                    .abs()
                    .dot(pose.scale * 0.5);
                ((pose.translation - top).dot(normal) - radius <= 0.003).then_some(pose)
            })
            .unwrap();
        let trace: Vec<_> = (0..90).map(|_| step()).collect();
        let travel = (trace.last().unwrap().translation - contact.translation).dot(downhill);
        if coefficient == 0.0 {
            assert!(travel >= 1.0, "low-friction travel: {travel} m");
            assert_eq!(first_slide.get_or_insert_with(|| trace.clone()), &trace);
        } else {
            assert!(travel.abs() <= 0.1, "high-friction travel: {travel} m");
        }
        preview.stop(&mut world);
        assert_eq!(world.get::<Transform>(cube_id), Some(&cube));
        assert_eq!(world.get::<Transform>(ramp_id), Some(&ramp));
        assert_eq!(snapshot(&mut world), before);
    }
}
