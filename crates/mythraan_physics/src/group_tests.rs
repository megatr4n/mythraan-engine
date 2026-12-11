use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};

use super::{BoxGroupError, BoxStartError, FallingBoxes};

fn cube(x: f32, y: f32) -> Transform {
    Transform {
        translation: Vec3::new(x, y, 0.0),
        ..Transform::IDENTITY
    }
}

#[test]
fn shared_boxes_stack_and_replay_the_same_poses() {
    let poses = [cube(0.0, 0.5), cube(0.0, 2.5)];
    let mut stack = FallingBoxes::new(&poses).unwrap();
    let mut replay = FallingBoxes::new(&poses).unwrap();
    assert_eq!(stack.pose(0, 1.0), Ok(poses[0]));
    assert_eq!(stack.pose(1, 1.0), Ok(poses[1]));
    for tick in 1..=240 {
        stack.step();
        replay.step();
        for (index, expected) in [0.5, 1.5].into_iter().enumerate() {
            let pose = stack.pose(index, 1.0).unwrap();
            assert_eq!(replay.pose(index, 1.0), Ok(pose));
            if tick > 180 {
                assert!((pose.translation.y - expected).abs() < 0.01, "{pose:?}");
                assert!(pose.translation.x.abs() < 0.01);
                assert!(pose.translation.z.abs() < 0.01);
            }
        }
    }
}

#[test]
fn falling_pillar_moves_a_cube_only_in_its_path() {
    let pillar = Transform {
        translation: Vec3::new(0.0, 1.8, 0.0),
        rotation: Quat::from_rotation_z(-0.55),
        scale: Vec3::new(0.55, 2.1, 0.55),
    };
    let target = Transform {
        scale: Vec3::splat(0.75),
        ..cube(1.2, 0.375)
    };
    let mut impact = FallingBoxes::new(&[pillar, target]).unwrap();
    let mut control = FallingBoxes::new(&[
        Transform {
            translation: pillar.translation - Vec3::X * 4.0,
            ..pillar
        },
        target,
    ])
    .unwrap();
    for _ in 0..300 {
        impact.step();
        control.step();
    }
    let hit = impact.pose(1, 1.0).unwrap();
    let missed = control.pose(1, 1.0).unwrap();
    assert!(hit.translation.x > target.translation.x + 0.03, "{hit:?}");
    assert!((missed.translation.x - target.translation.x).abs() < 0.005);
    assert_eq!(impact.pose(0, 1.0).unwrap().scale, pillar.scale);
}

#[test]
fn box_groups_allow_contact_and_reject_initial_penetration() {
    let first = cube(0.0, 0.5);
    for position in [Vec3::X, Vec3::X + Vec3::Y, Vec3::ONE] {
        let touching = Transform {
            translation: first.translation + position,
            ..first
        };
        assert!(FallingBoxes::new(&[first, touching]).is_ok());
    }
    assert!(matches!(
        FallingBoxes::new(&[first, cube(0.998, 0.5)]),
        Err(BoxGroupError::Overlap {
            first: 0,
            second: 1
        })
    ));
    assert!(matches!(
        FallingBoxes::new(&[first, cube(3.0, 0.49)]),
        Err(BoxGroupError::InvalidBox {
            index: 1,
            source: BoxStartError::BelowFloor,
        })
    ));
    assert!(matches!(FallingBoxes::new(&[]), Err(BoxGroupError::Empty)));
}

#[test]
fn group_overlap_uses_rotated_colliders_instead_of_world_bounds() {
    let first = Transform {
        translation: Vec3::Y * 2.0,
        rotation: Quat::from_rotation_y(0.78) * Quat::from_rotation_z(0.12),
        scale: Vec3::new(1.8, 1.4, 0.3),
    };
    let normal = first.rotation * Vec3::Z;
    let at_distance = |distance| Transform {
        translation: first.translation + normal * distance,
        ..first
    };
    assert!(FallingBoxes::new(&[first, at_distance(0.32)]).is_ok());
    assert!(FallingBoxes::new(&[first, at_distance(0.3)]).is_ok());
    assert!(matches!(
        FallingBoxes::new(&[first, at_distance(0.297)]),
        Err(BoxGroupError::Overlap {
            first: 0,
            second: 1
        })
    ));
}
