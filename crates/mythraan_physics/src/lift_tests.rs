use mythraan_math::{glam::Vec3, transform::Transform};

use super::{BoxGroupError, BoxMotion, BoxPreviewError, BoxStartError, FallingBoxes};

fn fixture() -> [(Transform, BoxMotion); 3] {
    [
        (
            Transform {
                translation: Vec3::Y,
                scale: Vec3::new(2.6, 0.2, 2.0),
                ..Transform::IDENTITY
            },
            BoxMotion::Static,
        ),
        (
            Transform {
                translation: Vec3::Y * 2.7,
                ..Transform::IDENTITY
            },
            BoxMotion::Dynamic,
        ),
        (
            Transform {
                translation: Vec3::new(4.0, 2.7, 0.0),
                ..Transform::IDENTITY
            },
            BoxMotion::Dynamic,
        ),
    ]
}

#[test]
fn lift_carries_the_cube_through_contact() {
    let bodies = fixture();
    let mut fixed = FallingBoxes::with_bodies(&bodies).unwrap();
    let mut lifting = FallingBoxes::with_lift(&bodies, 0).unwrap();
    for _ in 0..300 {
        fixed.step();
        lifting.step();
    }
    let platform = lifting.pose(0, 1.0).unwrap();
    let platform_top = platform.translation.y + platform.scale.y * 0.5;
    let bottom = |sim: &FallingBoxes, index| sim.pose(index, 1.0).unwrap().translation.y - 0.5;
    assert!((bottom(&fixed, 1) - 1.1).abs() < 0.01);
    assert!((bottom(&lifting, 1) - platform_top).abs() < 0.01);
    assert!((bottom(&lifting, 1) - bottom(&fixed, 1) - 1.0).abs() < 0.01);
    assert!(bottom(&lifting, 2).abs() < 0.01);
    assert!(fixed.pose(0, 1.0).is_err());
}

#[test]
fn lift_interpolates_fixed_tick_poses_and_holds_the_top() {
    let bodies = fixture();
    let mut lifting = FallingBoxes::with_lift(&bodies, 0).unwrap();
    for tick in 0..=300 {
        let current = lifting.pose(0, 1.0).unwrap();
        let authored = bodies[0].0;
        assert_eq!(current.scale, authored.scale);
        assert_eq!(current.rotation, authored.rotation);
        assert_eq!(current.translation.x, authored.translation.x);
        assert_eq!(current.translation.z, authored.translation.z);
        match tick {
            0..=120 => assert_eq!(current, authored),
            180 => {
                assert_eq!(current.translation.y, 1.5);
                let previous = lifting.pose(0, 0.0).unwrap();
                let half = lifting.pose(0, 0.5).unwrap();
                assert!(previous.translation.y < half.translation.y);
                assert!(half.translation.y < current.translation.y);
            }
            240.. => assert_eq!(current.translation.y, 2.0),
            _ => {}
        }
        lifting.step();
    }
}

#[test]
fn lift_requires_a_valid_platform_and_dynamic_body() {
    let mut bodies = fixture();
    assert!(matches!(
        FallingBoxes::with_lift(&bodies[..1], 0),
        Err(BoxPreviewError::NoDynamicBody)
    ));
    for index in [1, bodies.len()] {
        assert!(matches!(
            FallingBoxes::with_lift(&bodies, index),
            Err(BoxPreviewError::Group(BoxGroupError::InvalidBox {
                index: invalid,
                source: BoxStartError::InvalidPose,
            })) if invalid == index
        ));
    }
    bodies[1].0.translation.y = 1.4;
    assert!(matches!(
        FallingBoxes::with_lift(&bodies, 0),
        Err(BoxPreviewError::Group(BoxGroupError::Overlap {
            first: 0,
            second: 1
        }))
    ));
}

#[test]
fn lift_keeps_authored_yaw_and_moves_along_world_y() {
    use mythraan_math::glam::Quat;

    let mut bodies = fixture();
    let authored = Transform {
        translation: Vec3::new(6.0, 1.0, -3.0),
        rotation: Quat::from_rotation_y(0.37),
        ..bodies[0].0
    };
    bodies[0].0 = authored;
    bodies[1].0.translation.x = authored.translation.x;
    bodies[1].0.translation.z = authored.translation.z;
    let mut preview = FallingBoxes::with_lift(&bodies, 0).unwrap();
    for _ in 0..300 {
        preview.step();
    }
    let lift = preview.pose(0, 1.0).unwrap();
    assert_eq!(lift.translation, authored.translation + Vec3::Y);
    assert!(lift.rotation.abs_diff_eq(authored.rotation, 1e-6));
    assert_eq!(lift.scale, authored.scale);
    let rider = preview.pose(1, 1.0).unwrap();
    assert!((rider.translation.y - 2.6).abs() < 0.01);
}
