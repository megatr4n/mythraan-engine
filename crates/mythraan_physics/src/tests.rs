use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};

use super::{FallError, FallingCube};

fn raised_cube() -> Transform {
    Transform {
        translation: Vec3::new(2.0, 2.0, 4.0),
        rotation: Quat::from_rotation_y(0.35),
        scale: Vec3::ONE,
    }
}

#[test]
fn cube_falls_onto_the_floor_and_replays_the_same_poses() {
    let start = raised_cube();
    let mut first = FallingCube::new(start).unwrap();
    let mut repeat = FallingCube::new(start).unwrap();
    let mut at_rest = None;
    for tick in 1..=180 {
        first.step();
        repeat.step();
        let pose = first.pose(1.0).unwrap();
        assert_eq!(pose, repeat.pose(1.0).unwrap());
        assert_eq!(pose.scale, start.scale);
        assert!(pose.translation.y >= 0.49, "tick {tick}: {pose:?}");
        if tick == 18 {
            assert!((0.5..1.6).contains(&pose.translation.y), "{pose:?}");
        }
        if tick >= 120 {
            let resting: &mut Transform = at_rest.get_or_insert(pose);
            assert!((pose.translation.y - 0.5).abs() < 0.01, "{pose:?}");
            assert!(pose.translation.abs_diff_eq(resting.translation, 0.001));
        }
    }
}

#[test]
fn interpolation_uses_the_two_simulated_poses_and_keeps_scale() {
    let start = raised_cube();
    let mut cube = FallingCube::new(start).unwrap();
    assert_eq!(cube.pose(0.55), Ok(start));
    cube.step();
    let next = cube.pose(1.0).unwrap();
    assert!(next.translation.y < start.translation.y);
    assert_eq!(cube.pose(0.0), Ok(start));
    let midway = cube.pose(0.5).unwrap();
    assert_eq!(
        midway.translation,
        start.translation.lerp(next.translation, 0.5)
    );
    assert_eq!(midway.scale, start.scale);
    assert_eq!(cube.pose(1.0), Ok(next));
}

#[test]
fn rejects_invalid_or_initially_penetrating_cubes() {
    let start = raised_cube();
    for invalid in [
        Transform {
            scale: Vec3::ZERO,
            ..start
        },
        Transform {
            scale: Vec3::new(1.0, 0.9, 1.0),
            ..start
        },
        Transform {
            rotation: Quat::from_rotation_x(0.4),
            ..start
        },
        Transform {
            translation: Vec3::NAN,
            ..start
        },
        Transform {
            translation: start.translation.with_y(0.49),
            ..start
        },
    ] {
        assert!(matches!(
            FallingCube::new(invalid),
            Err(FallError::InvalidStart)
        ));
    }
    assert!(
        FallingCube::new(Transform {
            translation: start.translation.with_y(0.5),
            ..start
        })
        .is_ok()
    );
}
