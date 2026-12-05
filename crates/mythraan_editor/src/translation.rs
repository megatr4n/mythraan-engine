use mythraan_ecs::{Entity, World};
use mythraan_math::glam::{Quat, Vec2, Vec3};
use mythraan_runtime::StudioView;

use crate::commands::DragTransform;

pub(super) const HANDLE_LENGTH: f32 = 56.0;
const HANDLE_RADIUS: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub(super) const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];

    pub(super) const fn index(self) -> usize {
        match self {
            Self::X => 0,
            Self::Y => 1,
            Self::Z => 2,
        }
    }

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
    handles_in_basis(view, pivot, scale, Quat::IDENTITY)
}

/// Projects three oriented axes while retaining their local labels.
pub(super) fn handles_in_basis(
    view: StudioView,
    pivot: Vec3,
    scale: f32,
    basis: Quat,
) -> [Option<Handle>; 3] {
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
    Axis::ALL.map(|axis| {
        let step = matrix * (basis * axis.vector()).extend(0.0);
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

pub(super) fn hit(handles: [Option<Handle>; 3], pointer: Vec2) -> Option<Handle> {
    handles
        .into_iter()
        .flatten()
        .filter_map(|handle| {
            let delta = pointer - handle.origin;
            let along = delta.dot(handle.direction);
            // Leave the common pivot free and include the arrowhead in the hit region.
            if along < 10.0 {
                return None;
            }
            let distance = (delta - along.min(HANDLE_LENGTH) * handle.direction).length_squared();
            (distance <= HANDLE_RADIUS * HANDLE_RADIUS).then_some((distance, handle))
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, handle)| handle)
}

/// One drag of one entity generation, measured against the original camera and pivot.
pub(super) struct Drag {
    transform: DragTransform,
    handle: Handle,
    pointer_start: f32,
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
        let handle = hit(handles(view, transform.start.translation, scale), point)?;
        Some(Self {
            transform,
            handle,
            pointer_start: handle.distance(point)?,
        })
    }

    pub(super) const fn axis(&self) -> Axis {
        self.handle.axis
    }

    pub(super) fn matches(&self, world: &World, selected: Option<Entity>) -> bool {
        self.transform.matches(world, selected)
    }

    pub(super) fn update(&mut self, world: &mut World, point: Vec2) {
        if let Some(position) = self.handle.distance(point) {
            let delta = position - self.pointer_start;
            let mut next = self.transform.start;
            next.translation += self.axis().vector() * delta;
            self.transform.apply(world, next);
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
    fn local_handle_keeps_its_label_when_rotation_aligns_it_with_another_world_axis() {
        let pivot = Vec3::new(1.0, 1.0, -5.0);
        let view = view(Vec3::new(5.0, 4.0, 1.0), pivot);
        let scale = 1.5;
        let world_y = handles(view, pivot, scale)[1].unwrap();
        let basis = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let local_x = handles_in_basis(view, pivot, scale, basis)[0].unwrap();
        assert!(local_x.axis == Axis::X);
        // Independent projection evaluations can differ by a few f32 ULPs.
        assert!((local_x.origin - world_y.origin).length() < 0.001);
        assert!((local_x.direction - world_y.direction).length() < 1e-5);
        let pointer = local_x.origin + local_x.direction * 33.0;
        assert!(
            (local_x.distance(pointer).unwrap() - world_y.distance(pointer).unwrap()).abs() < 1e-4
        );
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

    #[test]
    fn drag_applies_an_absolute_axis_offset_and_cancels_exactly() {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        let start = Transform {
            translation: Vec3::new(1.0, 0.0, -5.0),
            rotation: Quat::from_rotation_x(0.35),
            scale: Vec3::new(0.4, 1.3, 2.4),
        };
        world.insert(entity, start).unwrap();
        let view = view(Vec3::new(5.0, 4.0, 1.0), start.translation);
        let axis = handles(view, start.translation, 1.0)[0].unwrap();
        let press = axis.origin + axis.direction * 38.0;
        assert!(hit([Some(axis), None, None], axis.origin).is_none());
        let mut drag = Drag::begin(&world, entity, view, 1.0, press).unwrap();
        let target = press + axis.direction * 42.0 + axis.direction.perp() * 80.0;
        drag.update(&mut world, target);
        let moved = *world.get::<Transform>(entity).unwrap();
        assert!(moved.translation.x > start.translation.x);
        let expected = axis.distance(target).unwrap() - axis.distance(press).unwrap();
        assert!((moved.translation.x - start.translation.x - expected).abs() < 1e-5);
        assert_eq!(moved.translation.y, start.translation.y);
        assert_eq!(moved.translation.z, start.translation.z);
        assert_eq!(moved.rotation, start.rotation);
        assert_eq!(moved.scale, start.scale);
        drag.update(&mut world, target);
        assert_eq!(world.get::<Transform>(entity), Some(&moved));
        drag.cancel(&mut world);
        assert_eq!(world.get::<Transform>(entity), Some(&start));
    }

    #[test]
    fn obsolete_drag_never_writes_over_an_external_edit_or_reused_slot() {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        let start = Transform {
            translation: Vec3::NEG_Z * 4.0,
            ..Transform::IDENTITY
        };
        world.insert(entity, start).unwrap();
        let view = view(Vec3::new(3.0, 2.0, 0.0), start.translation);
        let axis = handles(view, start.translation, 1.0)[0].unwrap();
        let press = axis.origin + axis.direction * 38.0;
        let mut external = Drag::begin(&world, entity, view, 1.0, press).unwrap();
        let mut stale = Drag::begin(&world, entity, view, 1.0, press).unwrap();
        let replacement = Transform {
            translation: start.translation + Vec3::Y,
            ..start
        };
        world.insert(entity, replacement).unwrap();
        external.update(&mut world, press + axis.direction * 20.0);
        external.cancel(&mut world);
        assert_eq!(world.get::<Transform>(entity), Some(&replacement));
        assert!(world.despawn(entity));
        let reused = world.spawn().unwrap();
        assert_eq!(entity.index(), reused.index());
        world.insert(reused, start).unwrap();
        stale.update(&mut world, press + axis.direction * 40.0);
        stale.cancel(&mut world);
        assert_eq!(world.get::<Transform>(reused), Some(&start));
    }
}
