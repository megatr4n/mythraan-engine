use super::*;
use crate::studio::{physics_demo::PhysicsDemo, props::StudioProps, scene::Mode};
use crate::{StudioCapsule, StudioSceneRequest, studio_outliner};

fn fixture() -> (World, StudioProps, [Entity; 3]) {
    let (mut world, _, _) = Mode::PhysicsDemo(PhysicsDemo::Capsule).setup().unwrap();
    let props = StudioProps::new(&mut world).unwrap();
    let objects = studio_outliner(&world);
    assert_eq!(
        objects
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>(),
        ["Ramp", "Capsule", "Target Cube"]
    );
    (world, props, [0, 1, 2].map(|index| objects[index].0))
}

#[test]
fn capsule_demo_rejects_an_invalid_pose_and_scene_save() {
    let (mut world, mut props, entities) = fixture();
    let [ramp, capsule, cube] = entities;
    assert!(world.get::<StudioCapsule>(capsule).is_some());
    world.get_mut::<Transform>(capsule).unwrap().scale.x = 2.0;
    let before = entities.map(|entity| *world.get::<Transform>(entity).unwrap());
    let mut preview = Simulation::default();
    let error = preview
        .start(
            &world,
            [
                (ramp, BoxMotion::Static),
                (capsule, BoxMotion::Dynamic),
                (cube, BoxMotion::Dynamic),
            ],
            false,
        )
        .unwrap_err();
    assert!(
        matches!(error, SimulationError::Selection { prop, reason: StudioSimulationUnavailable::InvalidTransform } if prop == "Capsule")
    );
    assert!(!preview.active());
    assert_eq!(
        entities.map(|entity| *world.get::<Transform>(entity).unwrap()),
        before
    );
    let mut outliner = studio_outliner(&world);
    assert!(
        props
            .document_request(&mut world, &mut outliner, StudioSceneRequest::Snapshot)
            .is_err()
    );
}

#[test]
fn capsule_preview_step_and_stop_replay_the_authored_fixture() {
    let (mut world, _, entities) = fixture();
    let [ramp, capsule, cube] = entities;
    let poses = |world: &World| entities.map(|entity| *world.get::<Transform>(entity).unwrap());
    let start = poses(&world);
    let mut preview = Simulation::default();
    let mut samples = Vec::new();
    for end in [32, 170, 170] {
        preview
            .start(
                &world,
                [
                    (ramp, BoxMotion::Static),
                    (capsule, BoxMotion::Dynamic),
                    (cube, BoxMotion::Dynamic),
                ],
                false,
            )
            .unwrap();
        assert_eq!(
            preview
                .colliders(&world)
                .unwrap()
                .iter()
                .map(|collider| collider.entity)
                .collect::<Vec<_>>(),
            [ramp, cube]
        );
        preview
            .control(&mut world, StudioPreviewControl::Pause, Duration::ZERO)
            .unwrap();
        preview.advance(&mut world, Duration::from_secs(1)).unwrap();
        assert_eq!(poses(&world), start);
        for step in 0..end {
            preview
                .control(&mut world, StudioPreviewControl::Step, Duration::ZERO)
                .unwrap();
            assert_eq!(
                preview.0.as_ref().unwrap().time().unwrap().fixed_ticks(),
                step as u64 + 1
            );
            let current = poses(&world);
            if let Some(expected) = samples.get(step) {
                assert_eq!(current, *expected);
            } else {
                samples.push(current);
            }
        }
        let [fixed, body, target] = poses(&world);
        assert_eq!(fixed, start[0]);
        assert_ne!(body.rotation, start[1].rotation);
        if end == 170 {
            assert!(target.translation.x - start[2].translation.x >= 0.1);
        }
        preview.stop(&mut world);
        assert_eq!(poses(&world), start);
        assert!(!preview.active());
    }
}
