use mythraan_core::asset_id::AssetId;
use mythraan_math::{
    aabb::Aabb,
    glam::{Quat, Vec3},
};
use mythraan_render::scene::{MaterialRef, MeshRef};

use super::*;
use crate::{
    StudioSceneRequest, StudioSceneResponse, studio::props::StudioProps,
    studio_edit::ImportedStudioMesh, studio_outliner, studio_simulation::tests::raised_prop,
};

const PLATFORM_ASSET: AssetId = AssetId::from_bytes([0x26; 16]);
const PLATFORM_BOUNDS: Aabb = Aabb {
    min: Vec3::new(1.2, 0.1, -1.25),
    max: Vec3::new(3.8, 0.3, 0.75),
};

fn platform_fixture() -> (World, Entity, Entity, [Transform; 2]) {
    let root = Transform {
        translation: Vec3::Y * 0.95,
        rotation: Quat::from_rotation_y(0.35),
        scale: Vec3::new(1.25, 0.5, 0.9),
    };
    let center = root.to_matrix().transform_point3(PLATFORM_BOUNDS.center());
    let cube_start = Transform {
        translation: Vec3::new(center.x, 2.7, center.z),
        ..Transform::IDENTITY
    };
    let (mut world, cube, _) = raised_prop(cube_start);
    let mesh = world.get::<MeshRef>(cube).unwrap().clone();
    let material = world.get::<MaterialRef>(cube).unwrap().clone();
    let platform = world.spawn().unwrap();
    world
        .insert(platform, StudioName("Imported Platform".into()))
        .unwrap();
    world
        .insert(platform, StudioId { local: 2, order: 2 })
        .unwrap();
    world.insert(platform, root).unwrap();
    world.insert(platform, mesh).unwrap();
    world.insert(platform, material).unwrap();
    world
        .insert(
            platform,
            ImportedStudioMesh {
                id: PLATFORM_ASSET,
                bounds: PLATFORM_BOUNDS,
            },
        )
        .unwrap();
    (world, platform, cube, [root, cube_start])
}

#[test]
fn imported_platform_static_and_off_restore_v1_after_contact() {
    let (mut world, platform, cube, authored) = platform_fixture();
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
    let before = snapshot(&mut world);
    let authored_shape =
        StudioCollider::authored(&world, platform, StudioColliderRole::Static).unwrap();
    let mut preview = Simulation::default();
    let roles = [(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)];
    for (active, height) in [(&roles[..], 1.10), (&roles[..1], 0.0)] {
        preview
            .start(&world, active.iter().copied(), false)
            .unwrap();
        for _ in 0..300 {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        let colliders = preview.colliders(&world).unwrap();
        assert_eq!(colliders.len(), active.len());
        assert_eq!(
            colliders
                .iter()
                .find(|entry| entry.entity == platform)
                .copied(),
            (active.len() == 2).then_some(authored_shape)
        );
        let pose = *world.get::<Transform>(cube).unwrap();
        let bottom = pose.translation.y
            - (pose.rotation.conjugate() * Vec3::Y)
                .abs()
                .dot(pose.scale * 0.5);
        assert!((bottom - height).abs() < 0.01, "{bottom}");
        assert_eq!(world.get::<Transform>(platform), Some(&authored[0]));
        preview.stop(&mut world);
        assert_eq!(
            [platform, cube].map(|entity| *world.get::<Transform>(entity).unwrap()),
            authored
        );
        assert_eq!(snapshot(&mut world), before);
    }
}

#[test]
fn imported_placement_cannot_enter_dynamic_or_lift_roles() {
    let (world, platform, cube, _) = platform_fixture();
    let mut preview = Simulation::default();
    assert!(matches!(
        preview.start(&world, [(platform, BoxMotion::Dynamic)], false),
        Err(SimulationError::Selection { prop, reason: StudioSimulationUnavailable::UnsupportedSelection })
            if prop == "Imported Platform"
    ));
    assert!(matches!(
        preview.start_lift(&world, [(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)], platform, false),
        Err(SimulationError::InvalidLift(name)) if name == "Imported Platform"
    ));
    assert!(!preview.active());
    assert!(StudioCollider::authored(&world, platform, StudioColliderRole::Lift).is_none());
}

#[test]
fn overlapping_import_rejects_start_without_changing_either_pose() {
    let (mut world, platform, cube, authored) = platform_fixture();
    world.get_mut::<Transform>(cube).unwrap().translation.y = 1.45;
    let penetrated = *world.get::<Transform>(cube).unwrap();
    let mut preview = Simulation::default();
    let error = preview
        .start(
            &world,
            [(platform, BoxMotion::Static), (cube, BoxMotion::Dynamic)],
            false,
        )
        .unwrap_err();
    assert!(
        matches!(&error, SimulationError::Overlap { first, second }
        if (first == "Imported Platform" && second == "Cube")
            || (first == "Cube" && second == "Imported Platform")),
        "{error}"
    );
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(platform), Some(&authored[0]));
    assert_eq!(world.get::<Transform>(cube), Some(&penetrated));
}

#[test]
fn removed_import_drops_the_collider_and_restores_the_live_cube() {
    let (mut world, platform, cube, authored) = platform_fixture();
    let mut preview = Simulation::default();
    preview
        .start(
            &world,
            [(platform, BoxMotion::Static), (cube, BoxMotion::Dynamic)],
            false,
        )
        .unwrap();
    preview
        .advance(&mut world, Duration::from_millis(100))
        .unwrap();
    assert_ne!(world.get::<Transform>(cube), Some(&authored[1]));
    assert!(world.despawn(platform));
    let replacement = world.spawn().unwrap();
    assert_eq!(replacement.index(), platform.index());
    world.insert(replacement, Transform::IDENTITY).unwrap();
    let colliders = preview.colliders(&world).unwrap();
    assert_eq!(colliders.len(), 1);
    assert_eq!(colliders[0].entity, cube);
    assert!(matches!(
        preview.advance(&mut world, Time::FIXED_STEP),
        Err(SimulationError::StaleTarget)
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(cube), Some(&authored[1]));
    assert_eq!(
        world.get::<Transform>(replacement),
        Some(&Transform::IDENTITY)
    );
}

#[test]
fn multipart_placements_with_one_asset_are_independent_obstacles() {
    use crate::{
        StudioPropSnapshot,
        studio_edit::{ModelAsset, spawn_textured_model},
    };
    use std::sync::Arc;

    let (mut world, original, first_cube, authored) = platform_fixture();
    assert!(world.despawn(original));
    let mesh = world.get::<MeshRef>(first_cube).unwrap().clone();
    let material = world.get::<MaterialRef>(first_cube).unwrap().clone();
    let asset = Arc::new(ModelAsset {
        id: PLATFORM_ASSET,
        bounds: PLATFORM_BOUNDS,
        parts: vec![
            (mesh.clone(), material.clone()),
            (mesh.clone(), material.clone()),
        ],
    });
    let displacement = Vec3::X * 10.0;
    let place = |world: &mut World, id, offset| {
        spawn_textured_model(
            world,
            format!("Imported model {id}"),
            StudioId {
                local: id,
                order: id,
            },
            Arc::clone(&asset),
            Transform {
                translation: authored[0].translation + offset,
                ..authored[0]
            },
        )
        .unwrap()
    };
    let first = place(&mut world, 2, Vec3::ZERO);
    let second = place(&mut world, 3, displacement);
    let other_cube = world.spawn().unwrap();
    world
        .insert(other_cube, StudioName("Second Cube".into()))
        .unwrap();
    world
        .insert(other_cube, StudioId { local: 4, order: 4 })
        .unwrap();
    world.insert(other_cube, mesh).unwrap();
    world.insert(other_cube, material).unwrap();
    world
        .insert(
            other_cube,
            Transform {
                translation: authored[1].translation + displacement,
                ..authored[1]
            },
        )
        .unwrap();

    let first_box = StudioCollider::authored(&world, first, StudioColliderRole::Static).unwrap();
    let second_box = StudioCollider::authored(&world, second, StudioColliderRole::Static).unwrap();
    assert!((second_box.shape.center - first_box.shape.center).abs_diff_eq(displacement, 1e-6));
    assert_eq!(first_box.shape.half_extents, second_box.shape.half_extents);
    let roles = [
        (second, BoxMotion::Static),
        (other_cube, BoxMotion::Dynamic),
        (first_cube, BoxMotion::Dynamic),
        (first, BoxMotion::Static),
    ];
    let mut preview = Simulation::default();
    for (active, expected) in [(&roles[..], 1.60), (&roles[..3], 0.50)] {
        preview
            .start(&world, active.iter().copied(), false)
            .unwrap();
        let colliders = preview.colliders(&world).unwrap();
        assert_eq!(colliders.len(), active.len());
        assert!(colliders.contains(&second_box));
        assert_eq!(colliders.contains(&first_box), active.len() == 4);
        for _ in 0..300 {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        assert!(
            (world.get::<Transform>(first_cube).unwrap().translation.y - expected).abs() < 0.01
        );
        assert!((world.get::<Transform>(other_cube).unwrap().translation.y - 1.60).abs() < 0.01);
        preview.stop(&mut world);
        if active.len() == 4 {
            let mut placement = StudioPropSnapshot::capture(&world, first).unwrap();
            assert!(placement.remove(&mut world));
            assert!(world.is_alive(second));
        }
    }
}

#[test]
fn paused_drop_steps_through_imported_platform_contact_and_restores_v1() {
    use crate::StudioPreviewControl::{Pause, Resume, Step};

    let (mut world, platform, cube, authored) = platform_fixture();
    let roles = [(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)];
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut outliner = studio_outliner(&world);
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected V1 snapshot")
        };
        document.to_ron().unwrap()
    };
    let before = snapshot(&mut world);
    let mut preview = Simulation::default();
    preview
        .control(&mut world, Step, Duration::from_secs(12))
        .unwrap();
    assert!(!preview.active());

    for stop_at_contact in [false, true] {
        preview.start(&world, roles, false).unwrap();
        assert!(!preview.paused());
        assert_eq!(physics_time(&preview).fixed_ticks(), 0);
        assert_eq!(world.get::<Transform>(cube), Some(&authored[1]));

        preview.control(&mut world, Step, Duration::ZERO).unwrap();
        assert_eq!(physics_time(&preview).fixed_ticks(), 0);
        preview
            .advance(&mut world, Duration::from_nanos(83_333_333))
            .unwrap();
        let colliders = preview.colliders(&world).unwrap();
        let before_pause = physics_time(&preview);
        let long_delay = Duration::from_secs(12);
        preview.control(&mut world, Pause, long_delay).unwrap();
        preview.advance(&mut world, long_delay).unwrap();
        assert!(preview.paused());
        assert_eq!(physics_time(&preview), before_pause);
        assert_eq!(preview.colliders(&world).unwrap(), colliders);

        preview.control(&mut world, Step, long_delay).unwrap();
        assert!(preview.paused());
        assert_eq!(physics_time(&preview).fixed_ticks(), 5);
        let stepped = *world.get::<Transform>(cube).unwrap();
        assert!(stepped.translation.y < colliders[0].shape.center.y);
        assert_eq!(
            preview.colliders(&world).unwrap()[0].shape.center,
            stepped.translation
        );
        preview.control(&mut world, Resume, long_delay).unwrap();
        assert!(!preview.paused());
        assert_eq!(physics_time(&preview).fixed_ticks(), 5);
        preview.advance(&mut world, Duration::ZERO).unwrap();
        assert_eq!(world.get::<Transform>(cube), Some(&stepped));
        preview
            .advance(&mut world, Duration::from_nanos(1))
            .unwrap();
        assert_eq!(physics_time(&preview).fixed_ticks(), 6);
        assert!(world.get::<Transform>(cube).unwrap().translation.y <= stepped.translation.y);
        preview.control(&mut world, Pause, Duration::ZERO).unwrap();

        if stop_at_contact {
            for expected_tick in 7..=100 {
                preview.control(&mut world, Step, long_delay).unwrap();
                assert_eq!(physics_time(&preview).fixed_ticks(), expected_tick);
            }
            let bottom = world.get::<Transform>(cube).unwrap().translation.y - 0.5;
            assert!((bottom - 1.10).abs() < 0.01, "{bottom}");
        }
        preview.stop(&mut world);
        assert!(!preview.paused());
        assert_eq!(
            [platform, cube].map(|e| *world.get::<Transform>(e).unwrap()),
            authored
        );
        assert_eq!(snapshot(&mut world), before);
    }
}

#[test]
fn paused_preview_rolls_back_when_an_imported_participant_is_removed() {
    let (mut world, platform, cube, authored) = platform_fixture();
    let mut preview = Simulation::default();
    preview
        .start(
            &world,
            [(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)],
            false,
        )
        .unwrap();
    // A prior published pose must be restored without needing a physics tick.
    world.get_mut::<Transform>(cube).unwrap().translation.y = 2.0;
    preview
        .control(
            &mut world,
            crate::StudioPreviewControl::Pause,
            Duration::ZERO,
        )
        .unwrap();
    assert!(world.despawn(platform));
    let replacement = world.spawn().unwrap();
    assert_eq!(replacement.index(), platform.index());
    world.insert(replacement, Transform::IDENTITY).unwrap();
    assert!(matches!(
        preview.advance(&mut world, Duration::ZERO),
        Err(SimulationError::StaleTarget)
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(cube), Some(&authored[1]));
    assert_eq!(
        world.get::<Transform>(replacement),
        Some(&Transform::IDENTITY)
    );
}

fn physics_time(preview: &Simulation) -> Time {
    *preview
        .0
        .as_ref()
        .unwrap()
        .app
        .world()
        .resources()
        .get::<Time>()
        .unwrap()
}

#[test]
fn repeated_manual_steps_match_continuous_solver_poses_through_contact() {
    use crate::StudioPreviewControl::{Pause, Step};

    let (mut manual_world, manual_platform, manual_cube, _) = platform_fixture();
    let (mut running_world, running_platform, running_cube, _) = platform_fixture();
    let mut manual = Simulation::default();
    let mut running = Simulation::default();
    manual
        .start(
            &manual_world,
            [
                (manual_cube, BoxMotion::Dynamic),
                (manual_platform, BoxMotion::Static),
            ],
            false,
        )
        .unwrap();
    running
        .start(
            &running_world,
            [
                (running_cube, BoxMotion::Dynamic),
                (running_platform, BoxMotion::Static),
            ],
            false,
        )
        .unwrap();
    manual
        .control(&mut manual_world, Pause, Duration::ZERO)
        .unwrap();
    for tick in 1..=80 {
        let delay = Duration::from_secs(3);
        manual.advance(&mut manual_world, delay).unwrap();
        manual.control(&mut manual_world, Step, delay).unwrap();
        running
            .advance(&mut running_world, Time::FIXED_STEP)
            .unwrap();
        assert_eq!(physics_time(&manual).fixed_ticks(), tick);
        assert_eq!(physics_time(&running).fixed_ticks(), tick);
        let solver = running
            .0
            .as_ref()
            .unwrap()
            .app
            .world()
            .resources()
            .get::<FallingBoxes>()
            .unwrap();
        let expected = solver.pose(0, 1.0).unwrap();
        assert_eq!(
            manual_world.get::<Transform>(manual_cube),
            Some(&expected),
            "tick {tick}"
        );
    }
}

#[test]
fn rebound_preview_replays_and_stop_restores_the_authored_v2_scene() {
    use crate::{
        Restitution,
        StudioPreviewControl::{Pause, Step},
    };
    use mythraan_scene::ScenePhysicsRole;

    let (mut world, platform, cube, authored) = platform_fixture();
    world.insert(platform, ScenePhysicsRole::Static).unwrap();
    world.insert(cube, ScenePhysicsRole::Dynamic).unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut outliner = studio_outliner(&world);
    let mut snapshot = |world: &mut World| {
        let StudioSceneResponse::Snapshot(document) = props
            .document_request(world, &mut outliner, StudioSceneRequest::Snapshot)
            .unwrap()
        else {
            panic!("expected a physics scene snapshot")
        };
        assert_eq!(document.format_version(), 2);
        document.to_ron().unwrap()
    };
    let before = snapshot(&mut world);
    let roles = [(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)];
    let mut preview = Simulation::default();
    let bounce = Restitution::new(0.6).unwrap();
    let mut previous = None;
    for steps in [0, 26, 26] {
        preview
            .start_preview(
                &world,
                roles,
                None,
                false,
                |_| PreviewSurface {
                    restitution: bounce,
                    ..PreviewSurface::default()
                },
                |_| None,
            )
            .unwrap();
        for _ in 0..19 {
            preview.advance(&mut world, Time::FIXED_STEP).unwrap();
        }
        preview.control(&mut world, Pause, Duration::ZERO).unwrap();
        let trajectory: Vec<_> = (0..steps)
            .map(|_| {
                preview.control(&mut world, Step, Duration::ZERO).unwrap();
                *world.get::<Transform>(cube).unwrap()
            })
            .collect();
        if steps > 0 {
            let last = trajectory.last().unwrap();
            let radius = (last.rotation.conjugate() * Vec3::Y)
                .abs()
                .dot(last.scale * 0.5);
            assert!(last.translation.y - radius > 1.25);
            assert_eq!(
                previous.get_or_insert_with(|| trajectory.clone()),
                &trajectory
            );
        }
        preview.stop(&mut world);
        assert_eq!(snapshot(&mut world), before);
        assert_eq!(
            [platform, cube].map(|entity| *world.get::<Transform>(entity).unwrap()),
            authored
        );
    }
}
