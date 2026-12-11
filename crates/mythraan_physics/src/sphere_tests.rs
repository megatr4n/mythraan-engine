use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};

use super::{BoxMotion, FallingBoxes};

fn ramp() -> Transform {
    Transform {
        translation: Vec3::Y * 0.60,
        rotation: Quat::from_rotation_z(-20.0_f32.to_radians()),
        scale: Vec3::new(3.0, 0.16, 1.5),
    }
}

fn target() -> Transform {
    Transform {
        translation: Vec3::new(2.8, 0.375, 0.0),
        scale: Vec3::splat(0.75),
        ..Transform::IDENTITY
    }
}

#[test]
fn sphere_demo_control_keeps_the_target_in_place_without_the_ball() {
    let mut control =
        FallingBoxes::with_bodies(&[(ramp(), BoxMotion::Static), (target(), BoxMotion::Dynamic)])
            .unwrap();
    for _ in 0..200 {
        control.step();
        let pose = control.pose(1, 1.0).unwrap();
        assert!((pose.translation.x - target().translation.x).abs() < 0.001);
    }
}

fn body(pose: Transform, motion: BoxMotion, shape: crate::PreviewShape) -> crate::PreviewBody {
    (pose, motion, crate::PreviewBodySettings::default(), shape)
}

#[test]
fn sphere_pose_and_oriented_box_contact_use_the_actual_radius() {
    use crate::{BoxGroupError, BoxPreviewError, BoxStartError, PreviewShape};

    let at = |translation| Transform {
        translation,
        ..Transform::IDENTITY
    };
    let sphere = PreviewShape::Sphere(0.5);
    for radius in [-1.0, 0.0, f32::NAN, f32::INFINITY, 1.0e20] {
        assert_eq!(
            PreviewShape::Sphere(radius).validate(at(Vec3::Y), BoxMotion::Dynamic),
            Err(BoxStartError::InvalidPose)
        );
    }
    assert_eq!(
        sphere.validate(at(Vec3::Y * 0.5), BoxMotion::Dynamic),
        Ok(())
    );
    assert_eq!(
        sphere.validate(at(Vec3::Y * 0.499), BoxMotion::Dynamic),
        Err(BoxStartError::BelowFloor)
    );
    let ramp = ramp();
    let compare = |local| {
        let pos = ramp.translation + ramp.rotation * local;
        FallingBoxes::with_shapes(
            &[
                body(ramp, BoxMotion::Static, PreviewShape::Cuboid),
                body(at(pos), BoxMotion::Dynamic, sphere),
            ],
            None,
        )
    };
    assert!(compare(Vec3::Y * 0.58).is_ok());
    assert!(matches!(
        compare(Vec3::Y * 0.575),
        Err(BoxPreviewError::Group(BoxGroupError::Overlap {
            first: 0,
            second: 1
        }))
    ));
    assert!(compare(Vec3::new(0.0, 0.48, 1.15)).is_ok());
}

#[test]
fn a_long_ramp_still_rejects_sphere_penetration() {
    use crate::{BoxGroupError, BoxPreviewError, PreviewShape};

    let mut ramp = ramp();
    ramp.scale.z = 1.0e8;
    let ball = Transform {
        translation: ramp.translation + ramp.rotation * Vec3::new(0.0, 0.575, 0.0),
        ..Transform::IDENTITY
    };
    assert!(matches!(
        FallingBoxes::with_shapes(
            &[
                body(ramp, BoxMotion::Static, PreviewShape::Cuboid),
                body(ball, BoxMotion::Dynamic, PreviewShape::Sphere(0.5)),
            ],
            None
        ),
        Err(BoxPreviewError::Group(BoxGroupError::Overlap {
            first: 0,
            second: 1
        }))
    ));
}

#[test]
fn ball_rolls_on_the_ramp_and_transfers_momentum_to_the_cube() {
    use crate::PreviewShape;

    let ramp = ramp();
    let start = Transform {
        translation: ramp.translation + ramp.rotation * Vec3::new(-1.0, 0.59, 0.0),
        ..Transform::IDENTITY
    };
    let mut preview = FallingBoxes::with_shapes(
        &[
            body(ramp, BoxMotion::Static, PreviewShape::Cuboid),
            body(start, BoxMotion::Dynamic, PreviewShape::Sphere(0.5)),
            body(target(), BoxMotion::Dynamic, PreviewShape::Cuboid),
        ],
        None,
    )
    .unwrap();
    let handle = |index: usize| {
        preview.0.world.bodies[preview.0.bodies[index].as_ref().unwrap().handle].colliders()[0]
    };
    let ball_handle = handle(1);
    let cube_handle = handle(2);
    let ball = &preview.0.world.colliders[ball_handle];
    assert_eq!(ball.shape().as_ball().unwrap().radius, 0.5);
    assert!((ball.mass() - std::f32::consts::PI / 6.0).abs() < 1e-5);

    let mut hit = false;
    for tick in 1..=200 {
        preview.step();
        if tick == 45 {
            let pose = preview.pose(1, 1.0).unwrap();
            let on_ramp = ramp.rotation.inverse() * (pose.translation - ramp.translation);
            assert!((on_ramp.y - 0.58).abs() < 0.02, "{on_ramp:?}");
            assert!(on_ramp.x > -0.6 && on_ramp.x < 1.2, "{on_ramp:?}");
            let (axis, angle) = pose.rotation.to_axis_angle();
            assert!(angle > 0.5 && axis.z < -0.98, "{axis:?} {angle}");
        }
        hit |= preview
            .0
            .world
            .contact_pair(ball_handle, cube_handle)
            .is_some_and(|pair| pair.total_impulse_magnitude() > 0.0);
    }
    assert!(hit);
    assert!(preview.pose(2, 1.0).unwrap().translation.x > target().translation.x + 0.1);
}
