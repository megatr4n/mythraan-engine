use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};

use super::{BoxGroupError, BoxMotion, BoxPreviewError, BoxStartError, FallingBoxes};

#[test]
fn auto_mass_preserves_the_legacy_trace_and_ignores_fixed_overrides() {
    use crate::{PreviewBodySettings, PreviewMass};

    let ramp = boxed(Vec3::Y, Quat::IDENTITY, Vec3::new(2.0, 0.25, 2.0));
    let cube = boxed(Vec3::Y * 3.0, Quat::IDENTITY, Vec3::ONE);
    let legacy_inputs = [(ramp, BoxMotion::Static), (cube, BoxMotion::Dynamic)];
    let inputs = [
        (
            ramp,
            BoxMotion::Static,
            PreviewBodySettings {
                mass: PreviewMass::new(100.0),
                ..PreviewBodySettings::default()
            },
        ),
        (cube, BoxMotion::Dynamic, PreviewBodySettings::default()),
    ];
    for lift in [None, Some(0)] {
        let mut legacy = if let Some(index) = lift {
            FallingBoxes::with_lift(&legacy_inputs, index).unwrap()
        } else {
            FallingBoxes::with_bodies(&legacy_inputs).unwrap()
        };
        let mut preview = FallingBoxes::with_body_settings(&inputs, lift).unwrap();
        let colliders = &preview.0.world.colliders;
        let platform = colliders.iter().find_map(|(_, collider)| {
            let cuboid = collider.shape().as_cuboid()?;
            (cuboid.half_extents == ramp.scale * 0.5).then_some(collider)
        });
        assert_eq!(platform.unwrap().mass(), 1.0);
        let ticks = if cfg!(miri) { 100 } else { 300 };
        for _ in 0..ticks {
            legacy.step();
            preview.step();
            assert_eq!(preview.pose(1, 1.0), legacy.pose(1, 1.0));
            if lift.is_some() {
                assert_eq!(preview.pose(0, 1.0), legacy.pose(0, 1.0));
            }
        }
    }
}

#[test]
fn preview_friction_changes_sliding_on_a_tilted_platform() {
    use crate::{Friction, PreviewSurface};

    let rotation = Quat::from_rotation_z(25.0_f32.to_radians());
    let normal = rotation * Vec3::Y;
    let downhill = rotation * Vec3::NEG_X;
    let ramp = boxed(Vec3::Y * 3.2, rotation, Vec3::new(12.0, 0.2, 3.0));
    let cube = boxed(ramp.translation + normal * 0.72, rotation, Vec3::ONE);
    let top = ramp.translation + normal * 0.1;
    let trace = |coefficient| {
        let surface = PreviewSurface {
            friction: Friction::new(coefficient).unwrap(),
            ..PreviewSurface::default()
        };
        let mut preview = FallingBoxes::with_surfaces(
            &[
                (ramp, BoxMotion::Static, PreviewSurface::default()),
                (cube, BoxMotion::Dynamic, surface),
            ],
            None,
        )
        .unwrap();
        let contact = (0..45)
            .find_map(|_| {
                preview.step();
                let pose = preview.pose(1, 1.0).unwrap();
                let radius = (pose.rotation.conjugate() * normal)
                    .abs()
                    .dot(pose.scale * 0.5);
                ((pose.translation - top).dot(normal) - radius <= 0.003).then_some(pose)
            })
            .expect("cube contacts the ramp");
        (0..90)
            .map(|_| {
                preview.step();
                let pose = preview.pose(1, 1.0).unwrap();
                let local = rotation.conjugate() * (pose.translation - top);
                assert!(local.x.abs() < 5.0 && local.z.abs() < 0.9, "{local}");
                assert!(local.y > 0.4 && local.y < 0.6, "{local}");
                (pose.translation - contact.translation).dot(downhill)
            })
            .collect::<Vec<_>>()
    };
    let low = trace(0.0);
    let high = trace(0.8);
    assert!(low[89] >= 1.0, "low-friction travel: {} m", low[89]);
    assert!(
        high[89].abs() <= 0.1,
        "high-friction travel: {} m",
        high[89]
    );
    assert_eq!(trace(0.0), low);
    assert_eq!(trace(0.8), high);
}

#[test]
fn preview_cuboid_matches_the_solver_wall_corners() {
    let wall = boxed(
        Vec3::new(2.0, 1.4, -1.3),
        Quat::from_rotation_z(0.31) * Quat::from_rotation_x(-0.22),
        Vec3::new(0.3, 1.4, 3.1),
    );
    let cube = boxed(Vec3::Y * 5.0, Quat::IDENTITY, Vec3::ONE);
    let simulation =
        FallingBoxes::with_bodies(&[(wall, BoxMotion::Static), (cube, BoxMotion::Dynamic)])
            .unwrap();
    let collider = simulation
        .0
        .world
        .colliders
        .iter()
        .find_map(|(_, collider)| {
            (collider.parent().is_none() && collider.shape().as_cuboid().is_some())
                .then_some(collider)
        })
        .unwrap();
    let model = BoxMotion::Static.cuboid(wall).unwrap();
    assert_eq!(model.center, wall.translation);
    assert_eq!(model.rotation, wall.rotation);
    assert_eq!(model.half_extents, Vec3::new(0.15, 0.7, 1.55));
    let pose = collider.position();
    let half = collider.shape().as_cuboid().unwrap().half_extents;
    for mask in 0..8 {
        let sign = |bit| if mask & bit == 0 { -1.0 } else { 1.0 };
        let corner = Vec3::new(sign(1), sign(2), sign(4));
        let expected = pose.translation + pose.rotation * (half * corner);
        let actual = model.center + model.rotation * (model.half_extents * corner);
        assert!(
            actual.abs_diff_eq(expected, 1e-6),
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn preview_cuboid_uses_the_same_role_validation_as_start() {
    let buried = boxed(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
    assert_eq!(
        BoxMotion::Dynamic.cuboid(buried),
        Err(BoxStartError::BelowFloor)
    );
    assert!(BoxMotion::Static.cuboid(buried).is_ok());
    let invalid = Transform {
        scale: Vec3::ZERO,
        ..buried
    };
    assert_eq!(
        BoxMotion::Static.cuboid(invalid),
        Err(BoxStartError::InvalidPose)
    );
}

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

#[test]
fn preview_restitution_changes_the_rebound_above_the_platform() {
    use crate::Restitution;

    let platform = boxed(Vec3::Y, Quat::IDENTITY, Vec3::new(2.6, 0.2, 2.0));
    let cube = boxed(Vec3::Y * 2.7, Quat::IDENTITY, Vec3::ONE);
    let trace = |value| {
        let mut preview = FallingBoxes::with_restitution(
            &[
                (platform, BoxMotion::Static, Restitution::default()),
                (cube, BoxMotion::Dynamic, Restitution::new(value).unwrap()),
            ],
            None,
        )
        .unwrap();
        (0..150)
            .map(|_| {
                preview.step();
                preview.pose(1, 1.0).unwrap()
            })
            .collect::<Vec<_>>()
    };
    let clearance = |pose: &Transform| {
        let radius = (pose.rotation.conjugate() * Vec3::Y)
            .abs()
            .dot(pose.scale * 0.5);
        pose.translation.y - radius - 1.10
    };
    let peak_after_contact = |poses: &[Transform]| {
        let first_contact = poses
            .iter()
            .position(|pose| clearance(pose) <= 0.01)
            .unwrap();
        poses[first_contact + 1..][..90]
            .iter()
            .map(clearance)
            .fold(0.0_f32, f32::max)
    };

    let resting = trace(0.0);
    let bouncing = trace(0.6);
    assert!(peak_after_contact(&resting) <= 0.01);
    assert!(clearance(resting.last().unwrap()).abs() < 0.01);
    let peak = peak_after_contact(&bouncing);
    assert!(peak >= 0.15, "peak clearance {peak:.6} m");
    assert_eq!(resting, trace(0.0));
    assert_eq!(bouncing, trace(0.6));

    let mut legacy =
        FallingBoxes::with_bodies(&[(platform, BoxMotion::Static), (cube, BoxMotion::Dynamic)])
            .unwrap();
    for pose in resting {
        legacy.step();
        assert_eq!(legacy.pose(1, 1.0).unwrap(), pose);
    }
}

#[test]
fn preview_restitution_does_not_change_fixed_or_lift_colliders() {
    use crate::Restitution;

    let inputs = [
        (
            boxed(Vec3::Y, Quat::IDENTITY, Vec3::new(2.6, 0.2, 2.0)),
            BoxMotion::Static,
            Restitution::new(1.0).unwrap(),
        ),
        (
            boxed(Vec3::Y * 2.7, Quat::IDENTITY, Vec3::ONE),
            BoxMotion::Dynamic,
            Restitution::new(0.6).unwrap(),
        ),
    ];
    for lift_index in [None, Some(0)] {
        let preview = FallingBoxes::with_restitution(&inputs, lift_index).unwrap();
        let mut values = preview
            .0
            .world
            .colliders
            .iter()
            .map(|(_, collider)| collider.restitution())
            .collect::<Vec<_>>();
        values.sort_by(f32::total_cmp);
        assert_eq!(values, [0.0, 0.0, 0.6]);
    }
}

#[test]
fn preview_friction_keeps_fixed_colliders_and_averaging_at_their_defaults() {
    use crate::{Friction, PreviewSurface};
    use rapier3d::prelude::CoefficientCombineRule;

    let inputs = [
        (Vec3::Y, BoxMotion::Static, 1.0),
        (Vec3::Y * 3.0, BoxMotion::Dynamic, 0.0),
        (Vec3::new(2.0, 3.0, 0.0), BoxMotion::Dynamic, 0.8),
    ]
    .map(|(position, motion, coefficient)| {
        let pose = boxed(position, Quat::IDENTITY, Vec3::ONE);
        let surface = PreviewSurface {
            friction: Friction::new(coefficient).unwrap(),
            ..PreviewSurface::default()
        };
        (pose, motion, surface)
    });
    let friction_values = |preview: &FallingBoxes| {
        let mut values = preview
            .0
            .world
            .colliders
            .iter()
            .map(|(_, collider)| {
                assert_eq!(
                    collider.friction_combine_rule(),
                    CoefficientCombineRule::Average
                );
                collider.friction()
            })
            .collect::<Vec<_>>();
        values.sort_by(f32::total_cmp);
        values
    };
    for lift in [None, Some(0)] {
        let preview = FallingBoxes::with_surfaces(&inputs, lift).unwrap();
        assert_eq!(friction_values(&preview), [0.0, 0.5, 0.5, 0.8]);
    }
    let legacy =
        FallingBoxes::with_bodies(&inputs.map(|(pose, motion, _)| (pose, motion))).unwrap();
    assert_eq!(friction_values(&legacy), [0.5; 4]);
}
