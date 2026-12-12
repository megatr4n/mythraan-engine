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
