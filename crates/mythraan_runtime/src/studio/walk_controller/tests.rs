use super::*;
use mythraan_math::glam::{Mat4, Quat};

fn camera() -> Camera {
    let eye = Vec3::new(0.0, 4.8, 4.0);
    Camera::looking_at(eye, eye + Vec3::new(0.0, -0.6, -1.0), 3.0).unwrap()
}

fn wall() -> Obstacle {
    Obstacle::from_model(Mat4::from_scale_rotation_translation(
        Vec3::new(3.0, 2.0, 0.10),
        Quat::IDENTITY,
        Vec3::Y,
    ))
    .unwrap()
}

#[test]
fn enters_at_eye_height_and_restores_the_exact_editor_camera() {
    let saved = camera();
    let mut eye = saved;
    let mut walking = WalkMode::enter(&mut eye, &[]).unwrap();
    assert_eq!(eye.position(), Vec3::new(0.0, 1.65, 4.0));
    assert!(eye.orientation().abs_diff_eq(saved.orientation(), 1e-6));
    walking.advance(
        &mut eye,
        Vec2::Y,
        Vec2::splat(0.1),
        true,
        Duration::from_millis(100),
        &[],
    );
    assert!(eye.position().z < 3.5);
    walking.leave(&mut eye);
    assert_eq!(eye, saved);

    let blocking = Obstacle::from_model(Mat4::from_translation(Vec3::new(0.0, 0.5, 4.0))).unwrap();
    assert!(WalkMode::enter(&mut eye, &[blocking]).is_none());
    assert_eq!(eye, saved);
}

#[test]
fn fixed_input_replay_tracks_the_same_path_at_30_60_and_144_hz() {
    let mut endpoints = Vec::new();
    for rate in [30_u64, 60, 144] {
        let start = Vec3::new(0.0, 4.8, 2.4);
        let mut eye = Camera::looking_at(start, start + Vec3::NEG_Z, 3.0).unwrap();
        let wall = [wall()];
        let mut walking = WalkMode::enter(&mut eye, &wall).unwrap();
        let mut previous = 0;
        for frame in 1..=rate / 2 {
            let now = frame * 1_000_000_000 / rate;
            walking.advance(
                &mut eye,
                Vec2::Y,
                Vec2::ZERO,
                true,
                Duration::from_nanos(now - previous),
                &wall,
            );
            previous = now;
        }
        assert!((eye.position().z - 0.351).abs() < 1e-4);
        for frame in rate / 2 + 1..=rate {
            let now = frame * 1_000_000_000 / rate;
            walking.advance(
                &mut eye,
                Vec2::ONE,
                Vec2::ZERO,
                false,
                Duration::from_nanos(now - previous),
                &wall,
            );
            previous = now;
        }
        endpoints.push(eye.position());
    }
    assert!(endpoints[0].x > 1.0);
    assert!(endpoints.iter().all(|p| p.abs_diff_eq(endpoints[0], 0.001)));
}

#[test]
fn caps_elapsed_and_clears_motion_credit_on_focus_loss() {
    let mut eye = camera();
    let initial = eye.position().z;
    let mut walking = WalkMode::enter(&mut eye, &[]).unwrap();
    let mut advance = |walking: &mut WalkMode, milliseconds| {
        walking.advance(
            &mut eye,
            Vec2::Y,
            Vec2::ZERO,
            true,
            Duration::from_millis(milliseconds),
            &[],
        );
        eye.position().z
    };
    assert!((advance(&mut walking, 1000) - (initial - 0.6)).abs() < 1e-5);
    advance(&mut walking, 16);
    walking.clear_motion_credit();
    assert!((advance(&mut walking, 1) - (initial - 0.6)).abs() < 1e-5);
    assert!((advance(&mut walking, 16) - (initial - 0.7)).abs() < 1e-5);
}
