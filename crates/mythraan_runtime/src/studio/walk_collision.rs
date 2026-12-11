use mythraan_math::glam::{DVec2, DVec3, Mat4};

#[cfg(test)]
mod tests;

const HALF_WIDTH: f64 = 0.30;
const PLAYER_HEIGHT: f64 = 1.80;
const SKIN: f64 = 0.001;
const CONTACT_EPSILON: f64 = 1e-9;
const MAX_CONTACTS: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct Obstacle {
    center: DVec2,
    axes: [(DVec2, f64); 4],
}

impl Obstacle {
    pub(super) fn from_model(model: Mat4) -> Option<Self> {
        if !model.is_finite() {
            return None;
        }
        let [x, y, z] =
            [model.x_axis, model.y_axis, model.z_axis].map(|vector| vector.truncate().as_dvec3());
        let position = model.w_axis.truncate().as_dvec3();
        let right = x.try_normalize()?;
        let up = y.try_normalize()?;
        let forward = z.try_normalize()?;
        let tolerance = 1e-6;
        if !up.abs_diff_eq(DVec3::Y, tolerance)
            || right.y.abs() > tolerance
            || forward.y.abs() > tolerance
            || !right.cross(up).abs_diff_eq(forward, tolerance)
            || position.y + y.y * 0.5 <= 0.0
            || position.y - y.y * 0.5 >= PLAYER_HEIGHT
        {
            return None;
        }
        let half_right = horizontal(x) * 0.5;
        let half_forward = horizontal(z) * 0.5;
        let axes = [
            DVec2::X,
            DVec2::Y,
            horizontal(right).normalize(),
            horizontal(forward).normalize(),
        ];
        Some(Self {
            center: horizontal(position),
            axes: axes.map(|axis| {
                let player = HALF_WIDTH * axis.abs().element_sum();
                let obstacle = axis.dot(half_right).abs() + axis.dot(half_forward).abs();
                (axis, player + obstacle + SKIN)
            }),
        })
    }

    fn overlaps(&self, position: DVec2) -> bool {
        let relative = position - self.center;
        self.axes
            .iter()
            .all(|&(axis, extent)| relative.dot(axis).abs() < extent - CONTACT_EPSILON)
    }

    fn sweep(&self, position: DVec2, delta: DVec2) -> Option<Contact> {
        let offset = position - self.center;
        let mut entry = f64::NEG_INFINITY;
        let mut exit = f64::INFINITY;
        let mut normal = DVec2::ZERO;
        // Ignore roundoff from projecting a slide onto its tangent.
        let parallel_epsilon = 4.0 * f64::EPSILON * delta.abs().max_element();
        // All four projected intervals must overlap at the same time.
        for (axis, extent) in self.axes {
            let origin = offset.dot(axis);
            let motion = delta.dot(axis);
            let speed = motion.abs();
            if speed <= parallel_epsilon {
                if origin.abs() >= extent - CONTACT_EPSILON {
                    return None;
                }
                continue;
            }
            let direction = motion.signum();
            let approach = -extent - origin * direction;
            let departure = extent - origin * direction;
            if departure <= CONTACT_EPSILON {
                return None;
            }
            // Measure contact tolerance in metres before dividing by the projected speed.
            let near = if (-CONTACT_EPSILON..=0.0).contains(&approach) {
                0.0
            } else {
                approach / speed
            };
            let far = departure / speed;
            if near > entry {
                entry = near;
                normal = -axis * direction;
            }
            exit = exit.min(far);
        }
        ((0.0..=1.0).contains(&entry) && exit > entry).then_some(Contact {
            time: entry,
            normal,
        })
    }
}

struct Contact {
    time: f64,
    normal: DVec2,
}

fn horizontal(point: DVec3) -> DVec2 {
    DVec2::new(point.x, point.z)
}

pub(super) fn can_stand(position: DVec2, obstacles: &[Obstacle]) -> bool {
    position.is_finite() && !obstacles.iter().any(|obstacle| obstacle.overlaps(position))
}

pub(super) fn move_box(mut position: DVec2, mut delta: DVec2, obstacles: &[Obstacle]) -> DVec2 {
    if !can_stand(position, obstacles) {
        return position;
    }
    for _ in 0..MAX_CONTACTS {
        let contact = obstacles
            .iter()
            .filter_map(|obstacle| obstacle.sweep(position, delta))
            .min_by(|a, b| a.time.total_cmp(&b.time));
        let Some(contact) = contact else {
            return position + delta;
        };
        position += delta * contact.time;
        delta *= 1.0 - contact.time;
        delta -= contact.normal * delta.dot(contact.normal);
    }
    position
}
