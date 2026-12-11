use mythraan_math::{
    glam::{DVec3, Quat, Vec3},
    transform::Transform,
};

use super::{BoxStartError, FallingBox};

pub(super) fn tilted_props() -> [Transform; 3] {
    [
        (Vec3::ONE, Quat::from_rotation_x(0.38)),
        (
            Vec3::new(1.8, 1.4, 0.3),
            Quat::from_rotation_z(0.35) * Quat::from_rotation_x(0.28),
        ),
        (Vec3::new(0.55, 2.1, 0.55), Quat::from_rotation_z(0.48)),
    ]
    .map(|(scale, rotation)| Transform {
        translation: Vec3::Y * 2.5,
        rotation,
        scale,
    })
}

fn lowest_corner(transform: Transform) -> f64 {
    let half = transform.scale.as_dvec3() * 0.5;
    let rotation = transform.rotation.as_dquat().normalize();
    let mut lowest = f64::INFINITY;
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                let corner = rotation * (half * DVec3::new(x, y, z));
                lowest = lowest.min(corner.y);
            }
        }
    }
    f64::from(transform.translation.y) + lowest
}

#[test]
fn box_floor_validation_matches_the_eight_rotated_corners() {
    for prop in tilted_props() {
        for rotation in [prop.rotation, Quat::from_rotation_y(0.39), Quat::IDENTITY] {
            let mut pose = Transform {
                translation: Vec3::ZERO,
                rotation,
                ..prop
            };
            let contact = -lowest_corner(pose) as f32;
            for offset in [0.002, 0.0, -0.002] {
                pose.translation.y = contact + offset;
                let actual = FallingBox::validate(pose);
                let expected = if offset >= 0.0 {
                    Ok(())
                } else {
                    Err(BoxStartError::BelowFloor)
                };
                assert_eq!(actual, expected, "{pose:?}");
            }
        }
    }
}

#[test]
fn box_validation_rejects_invalid_solver_inputs() {
    let [cube, ..] = tilted_props();
    for scale in [
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(1.0, -1.0, 2.0),
        Vec3::new(1.0, f32::NAN, 2.0),
        Vec3::splat(1e12),
        Vec3::splat(1e-12),
    ] {
        assert_eq!(
            FallingBox::validate(Transform { scale, ..cube }),
            Err(BoxStartError::InvalidPose)
        );
    }
    for rotation in [Quat::from_xyzw(0.0, 0.0, 0.0, 2.0), Quat::NAN] {
        assert_eq!(
            FallingBox::validate(Transform { rotation, ..cube }),
            Err(BoxStartError::InvalidPose)
        );
    }
    assert_eq!(
        FallingBox::validate(Transform {
            translation: Vec3::INFINITY,
            ..cube
        }),
        Err(BoxStartError::InvalidPose)
    );
}

#[test]
fn tilted_boxes_drop_and_settle_on_the_floor_reproducibly() {
    for start in tilted_props() {
        let mut body = FallingBox::new(start).unwrap();
        let mut repeat = FallingBox::new(start).unwrap();
        let mut stationary = None;
        assert_eq!(body.pose(0.0), Ok(start));
        for tick in 1..=240 {
            body.step();
            repeat.step();
            let pose = body.pose(1.0).unwrap();
            assert_eq!(pose, repeat.pose(1.0).unwrap());
            assert_eq!(pose.scale, start.scale);
            if tick == 18 {
                assert!(pose.translation.y < start.translation.y - 0.15);
            }
            if tick >= 180 {
                assert!(lowest_corner(pose).abs() < 0.01, "tick {tick}: {pose:?}");
                let previous: &mut Transform = stationary.get_or_insert(pose);
                assert!(pose.translation.abs_diff_eq(previous.translation, 0.001));
                assert!(pose.rotation.abs_diff_eq(previous.rotation, 0.001));
            }
        }
    }
}
