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
