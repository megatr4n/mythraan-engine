//! Right-handed camera movement and reversed-Z projection.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Quat, Vec2, Vec3, camera::rh::proj::directx::perspective_infinite_reverse};

const PITCH_LIMIT: f32 = 89.0_f32.to_radians();
const MAX_STEP_SECONDS: f32 = 0.1;

/// Projects camera-space points with an infinite far plane and NDC depth in
/// `[0, 1]`. Points on the near plane map to depth one.
pub fn reversed_perspective(fov_y: f32, aspect: f32, near: f32) -> Option<Mat4> {
    if !fov_y.is_finite()
        || fov_y <= 0.0
        || fov_y >= PI
        || !aspect.is_finite()
        || aspect <= 0.0
        || !near.is_finite()
        || near <= 0.0
    {
        return None;
    }
    let projection = perspective_infinite_reverse(fov_y, aspect, near);
    projection.is_finite().then_some(projection)
}

/// Free-look camera with world Y up and local negative Z forward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    position: Vec3,
    yaw: f32,
    pitch: f32,
    speed: f32,
}

impl Camera {
    /// Builds a camera looking toward a point, with speed in metres per second.
    ///
    /// Near-vertical views are limited to 89 degrees of pitch.
    pub fn looking_at(position: Vec3, target: Vec3, speed: f32) -> Option<Self> {
        if !speed.is_finite() || speed < 0.0 {
            return None;
        }
        let forward = (target - position).try_normalize()?;
        Some(Self {
            position,
            yaw: wrap_yaw((-forward.x).atan2(-forward.z)),
            pitch: forward
                .y
                .clamp(-1.0, 1.0)
                .asin()
                .clamp(-PITCH_LIMIT, PITCH_LIMIT),
            speed,
        })
    }

    /// Camera position in world space.
    pub fn position(self) -> Vec3 {
        self.position
    }

    /// The unit quaternion that rotates local axes into world space.
    pub fn orientation(self) -> Quat {
        (Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)).normalize()
    }

    /// Transforms world-space points into view space.
    pub fn view(self) -> Mat4 {
        let inverse = self.orientation().conjugate();
        Mat4::from_rotation_translation(inverse, inverse * -self.position)
    }

    /// Applies yaw and pitch in radians and moves along local right and forward.
    ///
    /// The displacement uses at most 0.1 seconds. Look input is displacement
    /// since the preceding step and is independent of elapsed time.
    pub fn step(&mut self, movement: Vec2, look: Vec2, elapsed_seconds: f32) {
        if look.is_finite() {
            self.yaw = wrap_yaw(self.yaw + wrap_yaw(look.x));
            self.pitch = (self.pitch + look.y).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        }
        if movement.is_finite() && elapsed_seconds.is_finite() {
            let movement = movement.clamp_length_max(1.0);
            let direction = self.orientation() * Vec3::new(movement.x, 0.0, -movement.y);
            let displacement =
                direction * (elapsed_seconds.clamp(0.0, MAX_STEP_SECONDS) * self.speed);
            let position = self.position + displacement;
            if position.is_finite() {
                self.position = position;
            }
        }
    }
}

fn wrap_yaw(yaw: f32) -> f32 {
    (yaw + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::Transform;

    #[test]
    fn projection_reverses_depth_and_rejects_invalid_inputs() {
        let projection = reversed_perspective(PI / 2.0, 2.0, 0.1).unwrap();
        for (distance, depth) in [(0.1, 1.0), (1.0, 0.1), (1000.0, 0.0001)] {
            let ndc = projection.project_point3(Vec3::new(distance, 0.0, -distance));
            assert!((ndc.x - 0.5).abs() < 1e-6);
            assert!((ndc.z - depth).abs() < 1e-6);
        }
        assert!(reversed_perspective(PI, 1.0, 0.1).is_none());
        assert!(reversed_perspective(1.0, 0.0, 0.1).is_none());
        assert!(reversed_perspective(1.0, 1.0, f32::NAN).is_none());
    }

    #[test]
    fn projection_preserves_webgpu_clip_edges() {
        let near = 0.25;
        let aspect = 16.0 / 9.0;
        let projection = reversed_perspective(PI / 3.0, aspect, near).unwrap();
        let half_height = near / 3.0_f32.sqrt();
        for sign in [-1.0, 1.0] {
            let point = Vec3::new(sign * half_height * aspect, sign * half_height, -near);
            assert!(
                projection
                    .project_point3(point)
                    .abs_diff_eq(Vec3::new(sign, sign, 1.0), 1e-6)
            );
        }
        assert!(projection.project_point3(Vec3::NEG_Z * (near * 0.5)).z > 1.0);
    }

    #[test]
    fn view_and_projection_follow_model_transform_in_order() {
        let model = Transform {
            translation: Vec3::new(1.0, 0.0, -1.0),
            rotation: Quat::from_rotation_z(PI / 2.0),
            scale: Vec3::ONE,
        }
        .to_matrix();
        let camera = Camera::looking_at(Vec3::X, Vec3::new(1.0, 0.0, -1.0), 2.0).unwrap();
        let view = camera.view();
        let projection = reversed_perspective(PI / 2.0, 1.0, 0.1).unwrap();
        assert!(
            view.transform_point3(camera.position())
                .abs_diff_eq(Vec3::ZERO, 1e-6)
        );
        assert!(
            (projection * view * model)
                .project_point3(Vec3::X)
                .abs_diff_eq(Vec3::new(0.0, 1.0, 0.1), 1e-6)
        );
    }

    #[test]
    fn movement_uses_local_axes_normalized_speed_and_capped_seconds() {
        let mut camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 2.0).unwrap();
        camera.step(Vec2::ONE, Vec2::ZERO, 100.0);
        assert!(
            camera
                .position()
                .abs_diff_eq(Vec3::new(1.0, 0.0, -1.0).normalize() * 0.2, 1e-6)
        );
        let before = camera.position();
        camera.step(Vec2::Y, Vec2::new(PI / 2.0, 0.0), 0.05);
        assert!((camera.position() - before).abs_diff_eq(Vec3::NEG_X * 0.1, 1e-6));
    }

    #[test]
    fn pitch_clamps_and_yaw_wraps_without_changing_orientation_length() {
        let mut camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 2.0).unwrap();
        camera.step(Vec2::ZERO, Vec2::new(5.0 * TAU + 0.3, 100.0), 0.0);
        assert!((camera.yaw - 0.3).abs() < 1e-5);
        assert_eq!(camera.pitch, PITCH_LIMIT);
        assert!((camera.orientation().length() - 1.0).abs() < 1e-6);
        camera.step(Vec2::ZERO, Vec2::new(0.0, -100.0), 0.0);
        assert_eq!(camera.pitch, -PITCH_LIMIT);
    }
}
