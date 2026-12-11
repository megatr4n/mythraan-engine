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
