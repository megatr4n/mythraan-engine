use super::*;
use mythraan_math::glam::{Quat, Vec3};

fn cuboid(x: f32, z: f32, width: f32, depth: f32, yaw: f32) -> Obstacle {
    Obstacle::from_model(Mat4::from_scale_rotation_translation(
        Vec3::new(width, 1.0, depth),
        Quat::from_rotation_y(yaw),
        Vec3::new(x, 0.5, z),
    ))
    .unwrap()
}

#[test]
fn fast_sweep_stops_at_a_thin_wall_and_can_move_away() {
    let wall = cuboid(0.0, 0.0, 0.10, 4.0, 0.0);
    for travel in [0.30, 0.60, 30.0] {
        let hit = move_box(DVec2::new(-0.5, 0.0), DVec2::X * travel, &[wall]);
        assert!((hit.x + 0.351).abs() < 1e-6, "{hit:?}");
        assert_eq!(move_box(hit, DVec2::X, &[wall]), hit);
        assert_eq!(move_box(hit, DVec2::NEG_X, &[wall]), hit + DVec2::NEG_X);
    }
}

#[test]
fn walks_along_the_wall_and_stops_at_a_second_contact() {
    let origin = DVec2::splat(-1.0);
    let wall = cuboid(0.0, 0.0, 0.10, 4.0, 0.0);
    let second = cuboid(0.0, 0.0, 4.0, 0.10, 0.0);
    let along = move_box(origin, DVec2::new(2.0, 1.0), &[wall]);
    assert!(along.abs_diff_eq(DVec2::new(-0.351, 0.0), 1e-6));
    let corner = DVec2::splat(-0.351);
    for walls in [[wall, second], [second, wall]] {
        assert!(move_box(origin, DVec2::splat(2.0), &walls).abs_diff_eq(corner, 1e-6));
    }
}

#[test]
fn nearly_parallel_steps_do_not_accumulate_penetration() {
    let wall = [cuboid(0.0, 0.0, 0.10, 4.0, 0.0)];
    let contact = move_box(DVec2::NEG_X, DVec2::X, &wall);
    let step = DVec2::new(5e-10, 0.05);
    let mut position = contact;
    for _ in 0..4 {
        position = move_box(position, step, &wall);
    }
    assert!(can_stand(position, &wall), "{position:?}");
    assert!(position.abs_diff_eq(contact + DVec2::Y * 0.20, 1e-12));
    assert_eq!(
        move_box(position, DVec2::NEG_X, &wall),
        position + DVec2::NEG_X
    );
}

#[test]
fn follows_a_rotated_crate_and_fits_a_clear_narrow_passage() {
    let crate_box = cuboid(0.0, 0.0, 2.0, 0.30, 45_f32.to_radians());
    let from = DVec2::new(0.7, 0.7);
    let to = DVec2::new(0.7, 1.5);
    assert!(move_box(from, to - from, &[crate_box]).abs_diff_eq(to, 1e-6));
    let hit = move_box(DVec2::splat(2.0), DVec2::splat(-2.0), &[crate_box]);
    assert!(
        hit.abs_diff_eq(DVec2::splat(0.3 + 0.151 / 2.0_f64.sqrt()), 1e-6),
        "{hit:?}"
    );

    let corridor = [
        cuboid(-0.355, 0.0, 0.10, 3.0, 0.0),
        cuboid(0.355, 0.0, 0.10, 3.0, 0.0),
    ];
    assert_eq!(
        move_box(DVec2::NEG_Y * 2.0, DVec2::Y * 4.0, &corridor),
        DVec2::Y * 2.0
    );
}

#[test]
fn excludes_overhead_below_ground_and_non_upright_geometry() {
    let model = |position| Mat4::from_translation(position);
    assert!(Obstacle::from_model(model(Vec3::Y * 2.5)).is_none());
    assert!(Obstacle::from_model(model(Vec3::NEG_Y * 0.5)).is_none());
    assert!(Obstacle::from_model(Mat4::from_rotation_x(0.1)).is_none());
    assert!(Obstacle::from_model(Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))).is_none());
    assert!(Obstacle::from_model(Mat4::from_scale(Vec3::new(0.0, 1.0, 1.0))).is_none());
    assert!(Obstacle::from_model(model(Vec3::splat(f32::NAN))).is_none());
}

#[test]
fn movement_is_blocked_if_an_edit_puts_the_player_inside_a_prop() {
    let wall = cuboid(0.0, 0.0, 0.10, 4.0, 0.0);
    assert!(!can_stand(DVec2::ZERO, &[wall]));
    assert_eq!(move_box(DVec2::ZERO, DVec2::X, &[wall]), DVec2::ZERO);
}
