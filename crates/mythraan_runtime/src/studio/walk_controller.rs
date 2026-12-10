use std::time::Duration;

use mythraan_math::{
    camera::Camera,
    glam::{DVec2, Vec2, Vec3},
};

use super::walk_collision::{Obstacle, can_stand, move_box};

#[cfg(test)]
mod colliders;
#[cfg(test)]
mod tests;

const EYE_HEIGHT: f32 = 1.65;
const WALK_SPEED: f64 = 3.0;
const SPRINT_SPEED: f64 = 6.0;
const TICKS_PER_SECOND: u64 = 60;
const TICK_CREDIT: u64 = 1_000_000_000;
const MAX_ELAPSED: Duration = Duration::from_millis(100);

pub(super) struct WalkMode {
    saved: Camera,
    look: Camera,
    position: DVec2,
    credit: u64,
}

impl WalkMode {
    pub(super) fn enter(camera: &mut Camera, obstacles: &[Obstacle]) -> Option<Self> {
        let eye = camera.position();
        let position = DVec2::new(f64::from(eye.x), f64::from(eye.z));
        if !can_stand(position, obstacles) {
            return None;
        }
        let mode = Self {
            saved: *camera,
            look: Camera::looking_at(Vec3::ZERO, camera.orientation() * Vec3::NEG_Z, 0.0)?,
            position,
            credit: 0,
        };
        *camera = mode.camera()?;
        Some(mode)
    }

    pub(super) fn leave(self, camera: &mut Camera) {
        *camera = self.saved;
    }

    pub(super) fn clear_motion_credit(&mut self) {
        self.credit = 0;
    }

    pub(super) fn advance(
        &mut self,
        camera: &mut Camera,
        movement: Vec2,
        look: Vec2,
        sprint: bool,
        elapsed: Duration,
        obstacles: &[Obstacle],
    ) {
        self.look.step(Vec2::ZERO, look, 0.0);
        let forward = self.look.orientation() * Vec3::NEG_Z;
        let forward = DVec2::new(f64::from(forward.x), f64::from(forward.z)).normalize();
        let right = DVec2::new(-forward.y, forward.x);
        let input = movement.as_dvec2().clamp_length_max(1.0);
        let speed = if sprint { SPRINT_SPEED } else { WALK_SPEED };
        let delta = (right * input.x + forward * input.y) * (speed / TICKS_PER_SECOND as f64);

        // Retain fractional ticks in integer credit so each 100 ms can advance six steps.
        self.credit += elapsed.min(MAX_ELAPSED).as_nanos() as u64 * TICKS_PER_SECOND;
        let steps = self.credit / TICK_CREDIT;
        self.credit %= TICK_CREDIT;
        if delta != DVec2::ZERO {
            for _ in 0..steps {
                self.position = move_box(self.position, delta, obstacles);
            }
        }
        if let Some(current) = self.camera() {
            *camera = current;
        }
    }

    fn camera(&self) -> Option<Camera> {
        let eye = Vec3::new(self.position.x as f32, EYE_HEIGHT, self.position.y as f32);
        Camera::looking_at(
            eye,
            eye + self.look.orientation() * Vec3::NEG_Z,
            WALK_SPEED as f32,
        )
    }
}
