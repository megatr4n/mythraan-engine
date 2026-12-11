use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};
use rapier3d::prelude::ColliderHandle;

use super::{BoxGroupError, BoxMotion, BoxPreviewError, BoxStartError, FallingBoxes};
use crate::{PreviewBodySettings, PreviewMass};

fn body(mass: f32) -> PreviewBodySettings {
    PreviewBodySettings {
        mass: Some(PreviewMass::new(mass).unwrap()),
        ..PreviewBodySettings::default()
    }
}

fn collider(preview: &FallingBoxes, index: usize) -> ColliderHandle {
    let handle = preview.0.bodies[index].as_ref().unwrap().handle;
    preview.0.world.bodies.get(handle).unwrap().colliders()[0]
}

#[test]
fn explicit_mass_uses_the_scaled_cuboid_inertia() {
    let scale = Vec3::new(2.0, 4.0, 6.0);
    for scale_factor in [1.0, 0.5] {
        let pose = Transform {
            translation: Vec3::Y * 3.0,
            scale: scale * scale_factor,
            ..Transform::IDENTITY
        };
        let auto = FallingBoxes::new(&[pose]).unwrap();
        let explicit =
            FallingBoxes::with_body_settings(&[(pose, BoxMotion::Dynamic, body(3.0))], None)
                .unwrap();
        assert_eq!(
            auto.0.world.colliders[collider(&auto, 0)].mass(),
            48.0 * scale_factor * scale_factor * scale_factor
        );
        let collider = &explicit.0.world.colliders[collider(&explicit, 0)];
        assert_eq!(collider.mass(), 3.0);
        assert!(collider.mass_properties().principal_inertia().abs_diff_eq(
            Vec3::new(13.0, 10.0, 5.0) * scale_factor * scale_factor,
            1e-5
        ));
    }
}

#[test]
fn extreme_explicit_inertia_rejects_the_correct_box() {
    let pose = Transform {
        translation: Vec3::Y,
        scale: Vec3::new(8.0e18, 3.5e-10, 3.5e-10),
        ..Transform::IDENTITY
    };
    assert!(FallingBoxes::new(&[pose]).is_ok());
    assert!(matches!(
        FallingBoxes::with_body_settings(&[(pose, BoxMotion::Dynamic, body(100.0))], None),
        Err(BoxPreviewError::Group(BoxGroupError::InvalidBox {
            index: 0,
            source: BoxStartError::InvalidPose,
        }))
    ));
}

#[test]
fn pillar_pushes_the_light_cube_farther_than_the_heavy_cube() {
    let pillar = Transform {
        translation: Vec3::new(0.0, 1.8, 0.0),
        rotation: Quat::from_rotation_z(-0.55),
        scale: Vec3::new(0.55, 2.1, 0.55),
    };
    let cube = Transform {
        translation: Vec3::new(1.2, 0.375, 0.0),
        scale: Vec3::splat(0.75),
        ..Transform::IDENTITY
    };
    let trace = |kilograms, missed| {
        let mut pillar = pillar;
        if missed {
            pillar.translation.x -= 4.0;
        }
        let mut preview = FallingBoxes::with_body_settings(
            &[
                (pillar, BoxMotion::Dynamic, PreviewBodySettings::default()),
                (cube, BoxMotion::Dynamic, body(kilograms)),
            ],
            None,
        )
        .unwrap();
        let [a, b] = [0, 1].map(|index| collider(&preview, index));
        let mut contact = None;
        for tick in 1..=120 {
            preview.step();
            if preview.0.world.contact_pair(a, b).is_some_and(|pair| {
                pair.has_any_active_contact() && pair.total_impulse_magnitude() > 0.0
            }) {
                contact.get_or_insert(tick);
            }
            if contact.is_some_and(|first| tick == first + 30) {
                break;
            }
        }
        let displacement = preview.pose(1, 1.0).unwrap().translation.x - cube.translation.x;
        (contact, displacement)
    };
    let light = trace(0.125, false);
    let heavy = trace(2.0, false);
    let miss = trace(0.125, true);
    assert_eq!((light.0, heavy.0, miss.0), (Some(45), Some(45), None));
    assert!(
        light.1 - heavy.1 >= 0.020 && heavy.1 >= 0.005,
        "{light:?} {heavy:?}"
    );
    assert!(miss.1.abs() < 0.001, "{miss:?}");
    assert_eq!(trace(0.125, false), light);
    assert_eq!(trace(2.0, false), heavy);
}
