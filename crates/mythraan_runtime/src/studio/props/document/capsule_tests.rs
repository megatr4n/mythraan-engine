use super::*;
use crate::{STUDIO_CAPSULE_MESH_ID, StudioCapsule, StudioTarget};
use mythraan_math::glam::{Quat, Vec3};

pub(in crate::studio) fn capsule_document() -> SceneDocument {
    let ramp = SceneDocument::from_ron(include_bytes!("ramp-v4.scene.ron")).unwrap();
    let ramp_pose = Transform::try_from(ramp.objects()[0].transform).unwrap();
    let mut objects = ramp.objects().to_vec();
    objects.push(SceneObject {
        id: 3,
        name: "Capsule 7".into(),
        transform: Transform {
            translation: ramp_pose.translation + ramp_pose.rotation * Vec3::new(-1.0, 0.556, 0.0),
            rotation: ramp_pose.rotation * Quat::from_rotation_x(1.4),
            ..Transform::IDENTITY
        }
        .into(),
        mesh: STUDIO_CAPSULE_MESH_ID,
        material: STUDIO_NEUTRAL_MATERIAL_ID,
    });
    SceneDocument::new(4, objects)
        .unwrap()
        .with_physics_roles([
            (1, ScenePhysicsRole::Static),
            (2, ScenePhysicsRole::Dynamic),
            (3, ScenePhysicsRole::Dynamic),
        ])
        .unwrap()
        .with_physics_surfaces([
            (2, ScenePhysicsSurface::new(0.5, 0.1).unwrap()),
            (3, ScenePhysicsSurface::new(0.5, 0.0).unwrap()),
        ])
        .unwrap()
        .with_physics_masses([(2, ScenePhysicsMass::new(0.421875).unwrap())])
        .unwrap()
}

#[test]
fn capsule_snapshot_round_trips_v4_and_rejects_an_invalid_replacement() {
    let valid = capsule_document();
    let canonical = valid.to_ron().unwrap();
    let (mut world, resources, _) = super::super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut rows = studio_outliner(&world);
    props
        .document_request(
            &mut world,
            &mut rows,
            StudioSceneRequest::Replace(valid.clone()),
        )
        .unwrap();
    let capsule = rows[2].0;
    let mesh = resources
        .mesh(world.get::<MeshRef>(capsule).unwrap())
        .unwrap();
    assert_eq!(mesh.bounds.max.y, 0.75);
    assert!(world.get::<StudioCapsule>(capsule).is_some());
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);

    let target = StudioTarget::capture(&world, capsule).unwrap();
    let before = rows.clone();
    let invalid = valid
        .with_physics_roles([
            (1, ScenePhysicsRole::Static),
            (2, ScenePhysicsRole::Dynamic),
            (3, ScenePhysicsRole::Lift),
        ])
        .unwrap();
    let error = props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Replace(invalid))
        .unwrap_err()
        .to_string();
    assert!(error.contains("object 3") && error.contains("capsule role"));
    assert_eq!(rows, before);
    assert_eq!(target.resolve(&world), Some(capsule));
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);

    world.get_mut::<Transform>(capsule).unwrap().scale.x = 2.0;
    assert!(
        props
            .snapshot(&world)
            .unwrap_err()
            .to_string()
            .contains("unit capsule scale")
    );
    world.get_mut::<Transform>(capsule).unwrap().scale = Vec3::ONE;
    world.insert(capsule, ScenePhysicsRole::Static).unwrap();
    assert!(
        props
            .snapshot(&world)
            .unwrap_err()
            .to_string()
            .contains("capsule role")
    );
    world.insert(capsule, ScenePhysicsRole::Dynamic).unwrap();
    world
        .insert(capsule, ScenePhysicsMass::new(1.0).unwrap())
        .unwrap();
    assert!(
        props
            .snapshot(&world)
            .unwrap_err()
            .to_string()
            .contains("automatic capsule mass")
    );
    world.remove::<ScenePhysicsMass>(capsule).unwrap();
    world.remove::<ScenePhysicsRole>(capsule).unwrap();
    let off = props.snapshot(&world).unwrap();
    assert_eq!(off.format_version(), 4);
    assert!(off.physics_roles().get(&3).is_none());
    assert_eq!(off.objects()[2].mesh, STUDIO_CAPSULE_MESH_ID);
}

#[test]
fn capsule_saved_v4_replays_the_impact_and_exactly_restores_on_stop() {
    use crate::studio::simulation::Simulation;
    use crate::{StudioPreviewControl, studio_world_from_document};
    use mythraan_physics::BoxMotion;
    use std::time::Duration;

    let authored = capsule_document().to_ron().unwrap();
    let reopened = SceneDocument::from_ron(authored.as_bytes()).unwrap();
    let (mut world, _) = studio_world_from_document(&reopened).unwrap();
    let rows = studio_outliner(&world);
    let [ramp, cube, capsule] = [0, 1, 2].map(|index| rows[index].0);
    let roles = [
        (ramp, BoxMotion::Static),
        (cube, BoxMotion::Dynamic),
        (capsule, BoxMotion::Dynamic),
    ];
    let poses = |world: &World| {
        [ramp, cube, capsule].map(|entity| *world.get::<Transform>(entity).unwrap())
    };
    let initial = poses(&world);
    let control = SceneDocument::from_ron(include_bytes!("ramp-v4.scene.ron")).unwrap();
    let (mut control_world, _) = studio_world_from_document(&control).unwrap();
    let control_rows = studio_outliner(&control_world);
    let mut control_preview = Simulation::default();
    control_preview
        .start(
            &control_world,
            [
                (control_rows[0].0, BoxMotion::Static),
                (control_rows[1].0, BoxMotion::Dynamic),
            ],
            false,
        )
        .unwrap();
    control_preview
        .control(
            &mut control_world,
            StudioPreviewControl::Pause,
            Duration::ZERO,
        )
        .unwrap();

    let mut preview = Simulation::default();
    let mut replay = Vec::new();
    for end in [25, 150, 150] {
        preview.start(&world, roles, false).unwrap();
        preview
            .control(&mut world, StudioPreviewControl::Pause, Duration::ZERO)
            .unwrap();
        for step in 0..end {
            preview
                .control(&mut world, StudioPreviewControl::Step, Duration::ZERO)
                .unwrap();
            let current = poses(&world);
            if let Some(expected) = replay.get(step) {
                assert_eq!(current, *expected);
            } else {
                replay.push(current);
                control_preview
                    .control(
                        &mut control_world,
                        StudioPreviewControl::Step,
                        Duration::ZERO,
                    )
                    .unwrap();
            }
        }
        let [ramp_pose, target, capsule_pose] = poses(&world);
        if end == 25 {
            let in_ramp =
                ramp_pose.rotation.inverse() * (capsule_pose.translation - ramp_pose.translation);
            let axis = ramp_pose.rotation.inverse() * capsule_pose.rotation * Vec3::Y;
            let surface = 0.5 * ramp_pose.scale.y
                + StudioCapsule::RADIUS
                + StudioCapsule::HALF_SEGMENT * axis.y.abs();
            assert!((in_ramp.y - surface).abs() < 0.035);
            assert!(capsule_pose.translation.x > initial[2].translation.x + 0.02);
            assert!((target.translation.x - initial[1].translation.x).abs() <= 0.001);
        } else {
            assert!(target.translation.x - initial[1].translation.x >= 0.10);
            let control_target = control_world.get::<Transform>(control_rows[1].0).unwrap();
            assert!((control_target.translation.x - initial[1].translation.x).abs() <= 0.001);
        }
        preview.stop(&mut world);
        assert_eq!(poses(&world), initial);
        assert!(!preview.active());
    }
    let props = StudioProps::new(&mut world).unwrap();
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), authored);
}

#[test]
fn resized_capsule_snapshots_keep_v4_bytes_and_reopen_at_default_size() {
    use crate::StudioCapsuleSize;
    use mythraan_render::scene::Mesh;

    let document = capsule_document();
    let canonical = document.to_ron().unwrap();
    let (mut world, mut resources) = crate::studio_world_from_document(&document).unwrap();
    let mut rows = studio_outliner(&world);
    let mut props = StudioProps::new(&mut world).unwrap();
    let capsule = rows[2].0;
    let target = StudioTarget::capture(&world, capsule).unwrap();
    let size = StudioCapsuleSize::new(0.45, 1.60).unwrap();
    world.insert(capsule, size).unwrap();
    let preview = resources.insert_mesh(Mesh::unit_cube());
    world.insert(capsule, preview).unwrap();
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);
    props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Replace(document))
        .unwrap();
    assert_eq!(target.resolve(&world), None);
    assert_eq!(
        StudioCapsuleSize::for_entity(&world, rows[2].0),
        Some(StudioCapsuleSize::default())
    );
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);
}
