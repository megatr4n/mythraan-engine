use super::*;
use crate::PreviewGeometry;

const CAPSULE: PreviewGeometry = PreviewGeometry::Capsule {
    half_segment: 0.45,
    radius: 0.3,
};

fn ramp() -> Transform {
    Transform {
        translation: Vec3::Y * 0.60,
        rotation: Quat::from_rotation_z(-20.0_f32.to_radians()),
        scale: Vec3::new(3.0, 0.16, 1.5),
    }
}

fn body(
    pose: Transform,
    motion: BoxMotion,
    shape: PreviewGeometry,
) -> (Transform, BoxMotion, PreviewBodySettings, PreviewGeometry) {
    (pose, motion, PreviewBodySettings::default(), shape)
}

#[test]
fn capsule_width_changes_the_outcome_at_the_same_gate() {
    let ramp = Transform {
        translation: Vec3::Y,
        rotation: Quat::from_rotation_z(-38.0_f32.to_radians()),
        scale: Vec3::new(3.0, 0.16, 1.75),
    };
    let posts = [-0.55, 0.55].map(|z| Transform {
        translation: Vec3::new(0.55, 0.95, z),
        scale: Vec3::new(0.24, 1.90, 0.30),
        ..Transform::IDENTITY
    });
    let start = Transform {
        translation: ramp.translation + ramp.rotation * Vec3::new(-1.0, 0.60, 0.0),
        rotation: ramp.rotation * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
        ..Transform::IDENTITY
    };
    for (radius, should_clear) in [(0.25, true), (0.45, false)] {
        let shape = PreviewGeometry::Capsule {
            half_segment: 0.35,
            radius,
        };
        let fixed = |pose| body(pose, BoxMotion::Static, PreviewGeometry::Cuboid);
        let inputs = [
            fixed(ramp),
            fixed(posts[0]),
            fixed(posts[1]),
            body(start, BoxMotion::Dynamic, shape),
        ];
        let mut run = FallingBoxes::with_geometry(&inputs, None).unwrap();
        let mut replay = FallingBoxes::with_geometry(&inputs, None).unwrap();
        let capsule = run.0.world.bodies[run.0.bodies[3].as_ref().unwrap().handle].colliders()[0];
        let post_handles = posts.map(|post| {
            run.0
                .world
                .colliders
                .iter()
                .find(|(_, collider)| collider.translation() == post.translation)
                .unwrap()
                .0
        });
        let mut first_contact = None;
        let mut cleared = None;
        let steps = if cfg!(miri) { 160 } else { 180 };
        for tick in 1..=steps {
            run.step();
            replay.step();
            let pose = run.pose(3, 1.0).unwrap();
            assert_eq!(pose, replay.pose(3, 1.0).unwrap());
            if pose.translation.x > 0.67 {
                cleared.get_or_insert(tick);
            }
            if post_handles.iter().any(|&post| {
                run.0
                    .world
                    .contact_pair(capsule, post)
                    .is_some_and(|pair| pair.total_impulse_magnitude() > 0.0)
            }) {
                first_contact.get_or_insert(tick);
            }
        }
        assert_eq!(
            cleared.is_some(),
            should_clear,
            "radius {radius}, passed {cleared:?}, contact {first_contact:?}, last pose {:?}",
            run.pose(3, 1.0)
        );
        assert_eq!(first_contact.is_none(), should_clear);
    }
}

#[test]
fn capsule_queries_use_the_rotated_ramp_in_either_input_order() {
    let mut ramp = ramp();
    for width in [1.5, 1.0e8] {
        ramp.scale.z = width;
        let check = |gap: f32, reversed: bool| {
            let pose = Transform {
                translation: ramp.translation + ramp.rotation * Vec3::Y * (0.38 + gap),
                rotation: ramp.rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                ..Transform::IDENTITY
            };
            let mut bodies = [
                body(ramp, BoxMotion::Static, PreviewGeometry::Cuboid),
                body(pose, BoxMotion::Dynamic, CAPSULE),
            ];
            if reversed {
                bodies.reverse();
            }
            FallingBoxes::with_geometry(&bodies, None)
        };
        for reversed in [false, true] {
            assert!(
                check(0.0, reversed).is_ok(),
                "width {width}, reversed {reversed}, touching"
            );
            assert!(
                matches!(
                    check(-0.005, reversed),
                    Err(BoxPreviewError::Group(BoxGroupError::Overlap {
                        first: 0,
                        second: 1
                    }))
                ),
                "width {width}, reversed {reversed}, penetrating"
            );
            assert!(check(0.005, reversed).is_ok());
        }
    }
}

#[test]
fn capsule_contacts_the_ramp_and_moves_the_cube_after_an_impulse() {
    let ramp = ramp();
    let start = Transform {
        translation: ramp.translation + ramp.rotation * Vec3::new(-1.0, 0.556, 0.0),
        rotation: ramp.rotation * Quat::from_rotation_x(1.4),
        ..Transform::IDENTITY
    };
    let cube = Transform {
        translation: Vec3::new(2.8, 0.375, 0.0),
        scale: Vec3::splat(0.75),
        ..Transform::IDENTITY
    };
    let inputs = [
        body(ramp, BoxMotion::Static, PreviewGeometry::Cuboid),
        body(start, BoxMotion::Dynamic, CAPSULE),
        body(cube, BoxMotion::Dynamic, PreviewGeometry::Cuboid),
    ];
    let mut run = FallingBoxes::with_geometry(&inputs, None).unwrap();
    let mut replay = FallingBoxes::with_geometry(&inputs, None).unwrap();
    let mut control = FallingBoxes::with_geometry(&[inputs[0], inputs[2]], None).unwrap();
    let collider = |index: usize| {
        run.0.world.bodies[run.0.bodies[index].as_ref().unwrap().handle].colliders()[0]
    };
    let capsule = collider(1);
    let target = collider(2);
    let ramp_handle = run
        .0
        .world
        .colliders
        .iter()
        .find(|(_, collider)| collider.translation() == ramp.translation)
        .unwrap()
        .0;
    let collider = &run.0.world.colliders[capsule];
    let shape = collider.shape().as_capsule().unwrap();
    assert_eq!(shape.radius, 0.3);
    assert!((shape.segment.length() - 0.9).abs() < f32::EPSILON);
    let expected_mass = std::f32::consts::PI * 0.3_f32.powi(2) * 0.9
        + 4.0 * std::f32::consts::PI / 3.0 * 0.3_f32.powi(3);
    assert!((collider.mass() - expected_mass).abs() < 1.0e-6);
    let mut ramp_hit = None;
    let mut cube_hit = None;
    for tick in 1..=200 {
        run.step();
        replay.step();
        control.step();
        let contact = |other| {
            run.0
                .world
                .contact_pair(capsule, other)
                .is_some_and(|pair| pair.total_impulse_magnitude() > 0.0)
        };
        if contact(ramp_handle) {
            ramp_hit.get_or_insert(tick);
        }
        let ball_pose = run.pose(1, 1.0).unwrap();
        let cube_pose = run.pose(2, 1.0).unwrap();
        assert_eq!(ball_pose, replay.pose(1, 1.0).unwrap());
        assert_eq!(cube_pose, replay.pose(2, 1.0).unwrap());
        if contact(target) && cube_hit.is_none() {
            let earlier = ramp_hit.expect("ramp contact");
            assert!(earlier < tick);
            assert!(
                ball_pose.translation.x > start.translation.x
                    && ball_pose.rotation != start.rotation
            );
            cube_hit = Some(tick);
        } else if cube_hit.is_none() {
            assert!((cube_pose.translation.x - cube.translation.x).abs() <= 0.001);
        }
        if cube_hit.is_some_and(|hit| tick == hit + 25) {
            let displaced = cube_pose.translation.x - cube.translation.x;
            assert!(displaced >= 0.1, "target displacement {displaced} m");
            assert!(
                (control.pose(1, 1.0).unwrap().translation.x - cube.translation.x).abs() <= 0.001
            );
            return;
        }
    }
    panic!(
        "ramp {ramp_hit:?}, cube {cube_hit:?}, final capsule {:?}",
        run.pose(1, 1.0)
    );
}
