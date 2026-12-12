use mythraan_math::glam::{Quat, Vec3};
use mythraan_scene::{SceneDocument, SceneObject};

use super::*;
use crate::studio::props::StudioProps;
use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioSphere, studio_outliner,
    studio_world_from_document,
};

fn fixture() -> (World, [Entity; 3]) {
    let ramp = Transform {
        translation: Vec3::Y * 0.60,
        rotation: Quat::from_rotation_z(-20.0_f32.to_radians()),
        scale: Vec3::new(3.0, 0.16, 1.5),
    };
    let ball = Transform {
        translation: ramp.translation + ramp.rotation * Vec3::new(-1.0, 0.59, 0.0),
        ..Transform::IDENTITY
    };
    let target = Transform {
        translation: Vec3::new(2.8, 0.375, 0.0),
        scale: Vec3::splat(0.75),
        ..Transform::IDENTITY
    };
    let objects = [("Ramp", ramp), ("Ball", ball), ("Target Cube", target)]
        .into_iter()
        .enumerate()
        .map(|(index, (name, transform))| SceneObject {
            id: index as u64 + 1,
            name: name.into(),
            transform: transform.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        })
        .collect();
    let (mut world, _) =
        studio_world_from_document(&SceneDocument::new(4, objects).unwrap()).unwrap();
    let rows = studio_outliner(&world);
    let entities = [0, 1, 2].map(|index| rows[index].0);
    world.insert(entities[1], StudioSphere).unwrap();
    (world, entities)
}

#[test]
fn sphere_group_rejects_invalid_scale_before_installing_a_session() {
    let (mut world, [ramp, ball, target]) = fixture();
    world.get_mut::<Transform>(ball).unwrap().scale.x = 2.0;
    let authored = *world.get::<Transform>(ball).unwrap();
    let mut preview = Simulation::default();
    assert!(matches!(
        preview.start(
            &world,
            [(ramp, BoxMotion::Static), (ball, BoxMotion::Dynamic), (target, BoxMotion::Dynamic)],
            false,
        ),
        Err(SimulationError::Selection { prop, reason: StudioSimulationUnavailable::InvalidTransform })
            if prop == "Ball"
    ));
    assert!(!preview.active());
    assert_eq!(world.get::<Transform>(ball), Some(&authored));
}

#[test]
fn sphere_preview_publishes_the_ball_pose_and_stop_restores_each_participant() {
    let (mut world, entities) = fixture();
    let pose = |world: &World| entities.map(|entity| *world.get::<Transform>(entity).unwrap());
    let [ramp, ball, target] = entities;
    let authored = pose(&world);
    let mut preview = Simulation::default();
    let mut expected = Vec::new();
    for end in [45, 155, 155] {
        preview
            .start(
                &world,
                [
                    (target, BoxMotion::Dynamic),
                    (ramp, BoxMotion::Static),
                    (ball, BoxMotion::Dynamic),
                ],
                false,
            )
            .unwrap();
        let cuboids = preview.colliders(&world).unwrap();
        assert_eq!(
            cuboids
                .iter()
                .map(|collider| collider.entity)
                .collect::<Vec<_>>(),
            [ramp, target]
        );
        preview
            .control(&mut world, StudioPreviewControl::Pause, Duration::ZERO)
            .unwrap();
        preview.advance(&mut world, Duration::from_secs(5)).unwrap();
        assert_eq!(pose(&world), authored);
        for tick in 1..=end {
            preview
                .control(&mut world, StudioPreviewControl::Step, Duration::ZERO)
                .unwrap();
            let current = pose(&world);
            if tick <= expected.len() {
                assert_eq!(current, expected[tick - 1]);
            } else {
                expected.push(current);
            }
            assert_eq!(
                preview.0.as_ref().unwrap().time().unwrap().fixed_ticks(),
                tick as u64
            );
        }
        let current = pose(&world);
        assert!(current[1].translation.x > authored[1].translation.x + 0.4);
        assert_ne!(current[1].rotation, authored[1].rotation);
        if end > 45 {
            assert!(current[2].translation.x > authored[2].translation.x + 0.1);
        }
        preview.stop(&mut world);
        assert!(!preview.active());
        assert_eq!(pose(&world), authored);
    }
}

#[test]
fn reopened_v4_sphere_hits_the_cube_and_stop_preserves_the_saved_scene() {
    let source = include_bytes!("../props/document/ramp-v4.scene.ron");
    let control = SceneDocument::from_ron(source).unwrap();
    let (mut world, _) = studio_world_from_document(&control).unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let ramp = studio_outliner(&world)[0].0;
    let ramp = *world.get::<Transform>(ramp).unwrap();
    let (sphere, _) = props.add_sphere(&mut world).unwrap();
    world.get_mut::<Transform>(sphere).unwrap().translation =
        ramp.translation + ramp.rotation * Vec3::new(-1.0, 0.59, 0.0);
    let saved = snapshot(&mut props, &mut world).to_ron().unwrap();
    let reopened = SceneDocument::from_ron(saved.as_bytes()).unwrap();
    assert_eq!(reopened.format_version(), 4);
    assert_eq!(reopened.physics_masses().len(), 1);

    let run = |document: &SceneDocument| {
        let (mut world, _) = studio_world_from_document(document).unwrap();
        let mut props = StudioProps::new(&mut world).unwrap();
        let rows = studio_outliner(&world);
        let target = rows[1].0;
        let before = *world.get::<Transform>(target).unwrap();
        let roles = rows.iter().map(|(entity, _)| {
            let motion = match world
                .get::<mythraan_scene::ScenePhysicsRole>(*entity)
                .unwrap()
            {
                mythraan_scene::ScenePhysicsRole::Dynamic => BoxMotion::Dynamic,
                _ => BoxMotion::Static,
            };
            (*entity, motion)
        });
        let mut preview = Simulation::default();
        preview.start(&world, roles, false).unwrap();
        preview
            .control(&mut world, StudioPreviewControl::Pause, Duration::ZERO)
            .unwrap();
        for _ in 0..150 {
            preview
                .control(&mut world, StudioPreviewControl::Step, Duration::ZERO)
                .unwrap();
        }
        let delta = world.get::<Transform>(target).unwrap().translation.x - before.translation.x;
        preview.stop(&mut world);
        assert_eq!(
            snapshot(&mut props, &mut world).to_ron().unwrap(),
            document.to_ron().unwrap()
        );
        delta
    };
    assert!(run(&control).abs() < 0.001);
    let delta = run(&reopened);
    assert!(delta > 0.10, "sphere did not move the target: {delta}");
    assert_eq!(run(&reopened), delta);
}

fn snapshot(props: &mut StudioProps, world: &mut World) -> SceneDocument {
    let mut rows = studio_outliner(world);
    let crate::StudioSceneResponse::Snapshot(document) = props
        .document_request(world, &mut rows, crate::StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected scene snapshot")
    };
    document
}
