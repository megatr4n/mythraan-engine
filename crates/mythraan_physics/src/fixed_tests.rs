use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};

use super::{BoxGroupError, BoxMotion, BoxPreviewError, BoxStartError, FallingBoxes};

fn boxed(translation: Vec3, rotation: Quat, scale: Vec3) -> Transform {
    Transform {
        translation,
        rotation,
        scale,
    }
}

fn settled(group: &mut FallingBoxes, index: usize) -> Transform {
    for _ in 0..300 {
        group.step();
    }
    group.pose(index, 1.0).unwrap()
}

fn fixed_pose(group: &FallingBoxes) -> rapier3d::prelude::Pose {
    let mut fixed = group.0.world.colliders.iter().filter(|(_, collider)| {
        collider.parent().is_none() && collider.shape().as_cuboid().is_some()
    });
    let (_, collider) = fixed.next().unwrap();
    assert!(fixed.next().is_none());
    *collider.position()
}

#[test]
fn raised_fixed_platform_supports_a_cube() {
    let platform = boxed(Vec3::Y * 1.0, Quat::IDENTITY, Vec3::new(2.6, 0.2, 2.0));
    let cube = boxed(Vec3::Y * 2.7, Quat::IDENTITY, Vec3::ONE);
    let mut preview =
        FallingBoxes::with_bodies(&[(platform, BoxMotion::Static), (cube, BoxMotion::Dynamic)])
            .unwrap();
    let support = fixed_pose(&preview);
    assert_eq!(support.translation, platform.translation);
    let cube = settled(&mut preview, 1);
    assert!((cube.translation.y - 0.5 - 1.1).abs() < 0.01, "{cube:?}");
    assert_eq!(fixed_pose(&preview), support);
}

#[test]
fn fixed_rotated_wall_blocks_the_falling_pillar() {
    let pillar = boxed(
        Vec3::Y * 1.8,
        Quat::from_rotation_z(-0.55),
        Vec3::new(0.55, 2.1, 0.55),
    );
    let wall = boxed(
        Vec3::new(1.05, 0.92, 0.0),
        Quat::from_rotation_y(0.12),
        Vec3::new(0.2, 1.9, 2.6),
    );
    let mut blocked =
        FallingBoxes::with_bodies(&[(pillar, BoxMotion::Dynamic), (wall, BoxMotion::Static)])
            .unwrap();
    let obstruction = fixed_pose(&blocked);
    assert_eq!(obstruction.rotation, wall.rotation);
    assert_eq!(obstruction.translation, wall.translation);
    let free = settled(&mut FallingBoxes::new(&[pillar]).unwrap(), 0);
    let stopped = settled(&mut blocked, 0);
    let wall_normal = wall.rotation * Vec3::X;
    let farthest = |pose: Transform| {
        let axis = pose.rotation.conjugate() * wall_normal;
        wall_normal.dot(pose.translation - wall.translation) + axis.abs().dot(pose.scale * 0.5)
    };
    assert!(farthest(free) > 0.15, "{free:?}");
    assert!(farthest(stopped) < -0.09, "{stopped:?}");
    assert_eq!(fixed_pose(&blocked), obstruction);
}

#[test]
fn mixed_start_allows_fixed_overlaps_but_rejects_dynamic_penetration() {
    use BoxMotion::{Dynamic, Static};

    let foundation = boxed(Vec3::ZERO, Quat::IDENTITY, Vec3::new(2.0, 0.2, 2.0));
    let cube = boxed(Vec3::Y * 0.6, Quat::IDENTITY, Vec3::ONE);
    assert!(
        FallingBoxes::with_bodies(&[(foundation, Static), (foundation, Static), (cube, Dynamic)])
            .is_ok()
    );
    assert!(matches!(
        FallingBoxes::with_bodies(&[(foundation, Static)]),
        Err(BoxPreviewError::NoDynamicBody)
    ));
    let buried = Transform {
        translation: Vec3::Y * 0.597,
        ..cube
    };
    assert!(matches!(
        FallingBoxes::with_bodies(&[(foundation, Static), (buried, Dynamic)]),
        Err(BoxPreviewError::Group(BoxGroupError::Overlap {
            first: 0,
            second: 1
        }))
    ));
    let invalid = Transform {
        scale: Vec3::ZERO,
        ..foundation
    };
    assert!(matches!(
        FallingBoxes::with_bodies(&[(cube, Dynamic), (invalid, Static)]),
        Err(BoxPreviewError::Group(BoxGroupError::InvalidBox {
            index: 1,
            source: BoxStartError::InvalidPose
        }))
    ));
}
