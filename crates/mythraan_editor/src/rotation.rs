use mythraan_ecs::{Entity, World};
use mythraan_math::glam::{Quat, Vec2, Vec3};
use mythraan_runtime::StudioView;

use crate::{commands::DragTransform, translation::Axis};

const RING_RADIUS: f32 = 58.0;
const SEGMENTS: usize = 48;
const HIT_RADIUS: f32 = 6.0;

#[derive(Clone, Copy)]
pub(super) struct Ring {
    pub axis: Axis,
    pivot: Vec3,
    radius: f32,
    view: StudioView,
    origin: Vec2,
    half: Vec2,
}

impl Ring {
    fn basis(self) -> (Vec3, Vec3) {
        match self.axis {
            Axis::X => (Vec3::Y, Vec3::Z),
            Axis::Y => (Vec3::Z, Vec3::X),
            Axis::Z => (Vec3::X, Vec3::Y),
        }
    }

    pub(super) fn points(self) -> [Vec2; SEGMENTS + 1] {
        let (u, v) = self.basis();
        let matrix = self.view.projection * self.view.camera.view();
        let center = matrix * self.pivot.extend(1.0);
        let u = matrix * (u * self.radius).extend(0.0);
        let v = matrix * (v * self.radius).extend(0.0);
        std::array::from_fn(|index| {
            let (sin, cos) = (std::f32::consts::TAU * index as f32 / SEGMENTS as f32).sin_cos();
            let clip = center + u * cos + v * sin;
            self.origin + (Vec2::new(clip.x, -clip.y) / clip.w + Vec2::ONE) * self.half
        })
    }

    fn radial(self, pointer: Vec2) -> Option<Vec2> {
        let ndc = (pointer - self.origin) / self.half - Vec2::ONE;
        let eye = self.view.camera.position();
        let projection = self.view.projection;
        let direction = self.view.camera.orientation()
            * Vec3::new(
                ndc.x / projection.x_axis.x,
                -ndc.y / projection.y_axis.y,
                -1.0,
            );
        let axis = self.axis.vector();
        let depth = (self.pivot - eye).dot(axis) / direction.dot(axis);
        if !depth.is_finite() || depth < projection.w_axis.z {
            return None;
        }
        let radial = eye + direction * depth - self.pivot;
        let (u, v) = self.basis();
        let planar = Vec2::new(radial.dot(u), radial.dot(v));
        if planar.length_squared() < (self.radius * 0.15).powi(2) {
            return None;
        }
        planar.try_normalize()
    }
}

pub(super) fn rings(view: StudioView, pivot: Vec3, scale: f32) -> [Option<Ring>; 3] {
    let Some(toward_eye) = (view.camera.position() - pivot).try_normalize() else {
        return [None; 3];
    };
    let depth = -view.camera.view().transform_point3(pivot).z;
    let half = Vec2::from_array(view.viewport.size.map(|px| px as f32)) * 0.5 / scale;
    let radius = RING_RADIUS * depth / (view.projection.y_axis.y * half.y);
    if !radius.is_finite() || radius <= 0.0 || depth - radius < view.projection.w_axis.z {
        return [None; 3];
    }
    let origin = Vec2::from_array(view.viewport.origin.map(|px| px as f32)) / scale;
    [Axis::X, Axis::Y, Axis::Z].map(|axis| {
        // Near edge-on, the projected ring and the ray-plane intersection are ambiguous.
        (toward_eye.dot(axis.vector()).abs() >= 0.20).then_some(Ring {
            axis,
            pivot,
            radius,
            view,
            origin,
            half,
        })
    })
}

pub(super) fn hit(rings: [Option<Ring>; 3], pointer: Vec2) -> Option<Ring> {
    rings
        .into_iter()
        .flatten()
        .filter_map(|ring| {
            let distance = ring
                .points()
                .windows(2)
                .map(|segment| {
                    let edge = segment[1] - segment[0];
                    let delta = pointer - segment[0];
                    let t =
                        (delta.dot(edge) / edge.length_squared().max(f32::EPSILON)).clamp(0.0, 1.0);
                    (delta - edge * t).length_squared()
                })
                .fold(f32::INFINITY, f32::min);
            (distance <= HIT_RADIUS * HIT_RADIUS).then_some((distance, ring))
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, ring)| ring)
}

pub(super) struct Drag {
    transform: DragTransform,
    ring: Ring,
    previous: Option<Vec2>,
    angle: f32,
}

impl Drag {
    pub(super) fn begin(
        world: &World,
        entity: Entity,
        view: StudioView,
        scale: f32,
        point: Vec2,
    ) -> Option<Self> {
        let transform = DragTransform::begin(world, entity)?;
        if !transform.start.rotation.is_normalized() {
            return None;
        }
        let ring = hit(rings(view, transform.start.translation, scale), point)?;
        Some(Self {
            transform,
            ring,
            previous: Some(ring.radial(point)?),
            angle: 0.0,
        })
    }

    pub(super) const fn axis(&self) -> Axis {
        self.ring.axis
    }

    pub(super) fn matches(&self, world: &World, selected: Option<Entity>) -> bool {
        self.transform.matches(world, selected)
    }

    pub(super) fn update(&mut self, world: &mut World, pointer: Vec2) {
        let next = self.ring.radial(pointer);
        if let (Some(previous), Some(current)) = (std::mem::replace(&mut self.previous, next), next)
        {
            let step = previous.perp_dot(current).atan2(previous.dot(current));
            if step != 0.0 {
                self.angle += step;
                let axis = self.axis().vector();
                let mut next = self.transform.start;
                next.rotation =
                    (Quat::from_axis_angle(axis, self.angle) * next.rotation).normalize();
                self.transform.apply(world, next);
            }
        }
    }

    pub(super) fn cancel(self, world: &mut World) {
        self.transform.cancel(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::{
        camera::{Camera, reversed_perspective},
        transform::Transform,
    };
    use mythraan_runtime::PixelRect;

    pub(super) fn view(eye: Vec3, pivot: Vec3) -> StudioView {
        StudioView {
            camera: Camera::looking_at(eye, pivot, 3.0).unwrap(),
            projection: reversed_perspective(60.0_f32.to_radians(), 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [54, 27],
                size: [864, 432],
            },
        }
    }

    #[test]
    fn hits_visible_rings_at_fractional_scale_and_hides_edge_on_rings() {
        let pivot = Vec3::new(1.0, 2.0, -3.0);
        for (index, axis) in [Axis::X, Axis::Y, Axis::Z].into_iter().enumerate() {
            let rings = rings(view(pivot + axis.vector() * 5.0, pivot), pivot, 1.5);
            assert_eq!(rings.iter().flatten().count(), 1);
            let ring = rings[index].unwrap();
            let samples = ring.points();
            assert!(hit(rings, samples[0]).is_some_and(|ring| ring.axis == axis));
            assert!(hit(rings, (samples[0] + samples[SEGMENTS / 2]) * 0.5).is_none());
            assert!((ring.radial(samples[SEGMENTS / 4]).unwrap() - Vec2::Y).length() < 1e-5);
        }
    }

    #[test]
    fn world_rotation_accumulates_across_the_wrap_and_reverts_exactly() {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        let start = Transform {
            translation: Vec3::new(0.0, 1.0, 0.0),
            rotation: Quat::from_rotation_x(0.6),
            scale: Vec3::new(0.4, 1.0, 2.0),
        };
        world.insert(entity, start).unwrap();
        let view = view(start.translation + Vec3::Z * 5.0, start.translation);
        let ring = rings(view, start.translation, 1.0)[2].unwrap();
        let samples = ring.points();
        let mut drag = Drag::begin(&world, entity, view, 1.0, samples[23]).unwrap();
        drag.update(&mut world, samples[25]);
        assert!((drag.angle.to_degrees() - 15.0).abs() < 1e-3);
        for point in samples[26..].iter().chain(&samples[1..=28]) {
            drag.update(&mut world, *point);
        }
        let angle = 397.5_f32;
        assert!((drag.angle.to_degrees() - angle).abs() < 1e-3);
        let result = *world.get::<Transform>(entity).unwrap();
        let expected = Quat::from_rotation_z(angle.to_radians()) * start.rotation;
        assert!(result.rotation.is_normalized());
        assert!(result.rotation.dot(expected).abs() > 0.99999);
        assert_eq!(result.translation, start.translation);
        assert_eq!(result.scale, start.scale);
        let center = (samples[0] + samples[SEGMENTS / 2]) * 0.5;
        drag.update(&mut world, center);
        drag.update(&mut world, samples[0]);
        assert_eq!(world.get::<Transform>(entity), Some(&result));
        drag.cancel(&mut world);
        assert_eq!(world.get::<Transform>(entity), Some(&start));
    }
}
