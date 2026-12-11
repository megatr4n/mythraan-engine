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
fn walks_sideways_at_rotated_wall_contact_then_backs_away() {
    let yaw = 1_f32.to_radians();
    let rotation = Quat::from_rotation_y(yaw);
    let center = Vec3::new(4.3358994, 0.7, 6.503849);
    let wall = [Obstacle::from_model(Mat4::from_scale_rotation_translation(
        Vec3::new(4.0, 1.4, 0.1),
        rotation,
        center,
    ))
    .unwrap()];
    let normal = rotation * Vec3::Z;
    let start = (center + 0.8 * normal).with_y(1.65);
    // The view and the wall are almost perpendicular, as after aiming with the mouse.
    let heading = f32::from_bits(yaw.to_bits() - 5);
    let forward = Quat::from_rotation_y(heading) * Vec3::NEG_Z;
    for side in [Vec2::NEG_X, Vec2::X] {
        let mut eye = Camera::looking_at(start, start + forward, 3.0).unwrap();
        let mut walking = WalkMode::enter(&mut eye, &wall).unwrap();
        let mut advance = |movement| {
            walking.advance(
                &mut eye,
                movement,
                Vec2::ZERO,
                false,
                Duration::from_millis(100),
                &wall,
            );
            eye.position()
        };
        for _ in 0..3 {
            advance(Vec2::Y);
        }
        let contact = advance(Vec2::ZERO);
        assert!(((contact - center).dot(normal) - 0.356_190).abs() < 1e-5);

        let slide = advance(side);
        let retreat = advance(Vec2::NEG_Y);
        assert!(
            (retreat - slide).dot(normal) > 0.29,
            "{side:?}: {slide:?} -> {retreat:?}"
        );
        assert!(
            slide.distance(contact) > 0.29,
            "{side:?}: {contact:?} -> {slide:?}"
        );
        assert!(((slide - contact).dot(normal)).abs() < 1e-5);
        assert!(advance(Vec2::Y).abs_diff_eq(slide, 1e-5));
    }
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
