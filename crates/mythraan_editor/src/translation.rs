use mythraan_math::glam::{Vec2, Vec3};
use mythraan_runtime::StudioView;

pub(super) const HANDLE_LENGTH: f32 = 56.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub(super) const fn vector(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Handle {
    pub(super) axis: Axis,
    pub(super) origin: Vec2,
    pub(super) direction: Vec2,
    speed: f32,
    depth_ratio: f32,
}

impl Handle {
    /// Inverts the projection along the axis. Parallel cursor motion is measured in points.
    pub(super) fn distance(self, pointer: Vec2) -> Option<f32> {
        let offset = (pointer - self.origin).dot(self.direction);
        let denominator = self.speed - offset * self.depth_ratio;
        // Refuse unstable motion near or across the vanishing point.
        if denominator < self.speed * 0.15 {
            return None;
        }
        let distance = offset / denominator;
        let depth = 1.0 + distance * self.depth_ratio;
        (distance.is_finite() && depth >= 0.15).then_some(distance)
    }
}

/// Projects the world axes at a flat studio prop's pivot.
pub(super) fn handles(view: StudioView, pivot: Vec3, scale: f32) -> [Option<Handle>; 3] {
    let matrix = view.projection * view.camera.view();
    let clip = matrix * pivot.extend(1.0);
    if !clip.is_finite() || clip.w <= 0.0 || clip.z > clip.w || scale <= 0.0 {
        return [None; 3];
    }
    let size = Vec2::from_array(view.viewport.size.map(|value| value as f32));
    let offset = Vec2::from_array(view.viewport.origin.map(|value| value as f32));
    let half_size = size * 0.5 / scale;
    let flip_y = Vec2::new(1.0, -1.0);
    let project = |x: f32, y: f32| Vec2::new(x, y) * flip_y;
    let projected = project(clip.x, clip.y) / clip.w;
    let origin = offset / scale + half_size * (projected + Vec2::ONE);
    let facing_speed = half_size.y * view.projection.y_axis.y / clip.w;
    [Axis::X, Axis::Y, Axis::Z].map(|axis| {
        let step = matrix * axis.vector().extend(0.0);
        let derivative = half_size * (project(step.x, step.y) - projected * step.w) / clip.w;
        let speed = derivative.length();
        let direction = derivative.try_normalize()?;
        if speed < facing_speed * 0.20 {
            return None;
        }
        let handle = Handle {
            axis,
            origin,
            direction,
            speed,
            depth_ratio: step.w / clip.w,
        };
        handle.distance(origin + direction * HANDLE_LENGTH)?;
        Some(handle)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::{
        camera::{Camera, reversed_perspective},
        glam::Vec3,
    };
    use mythraan_runtime::PixelRect;

    pub(super) fn view(eye: Vec3, pivot: Vec3) -> StudioView {
        StudioView {
            camera: Camera::looking_at(eye, pivot, 3.0).unwrap(),
            projection: reversed_perspective(60.0_f32.to_radians(), 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [60, 42],
                size: [800, 400],
            },
        }
    }

    #[test]
    fn projects_and_inverts_axes_at_fractional_scale() {
        let pivot = Vec3::new(1.0, 0.0, -5.0);
        let view = view(Vec3::new(5.0, 4.0, 1.0), pivot);
        let scale = 1.5;
        let matrix = view.projection * view.camera.view();
        for handle in handles(view, pivot, scale).map(Option::unwrap) {
            let ndc = matrix.project_point3(pivot + handle.axis.vector() * 0.8);
            let pixel = Vec2::new(60.0 + 400.0 * (1.0 + ndc.x), 42.0 + 200.0 * (1.0 - ndc.y));
            let point = pixel / scale + handle.direction.perp() * 9.0;
            assert!((handle.distance(point).unwrap() - 0.8).abs() < 1e-5);
        }
    }

    #[test]
    fn hides_axes_aligned_with_the_view_and_pivots_behind_the_near_plane() {
        let view = view(Vec3::ZERO, Vec3::NEG_Z);
        let [x, y, z] = handles(view, Vec3::NEG_Z * 3.0, 1.0);
        assert!(x.is_some() && y.is_some() && z.is_none());
        assert!(
            handles(view, Vec3::NEG_Z * 0.02, 1.0)
                .iter()
                .all(Option::is_none)
        );
    }
}
