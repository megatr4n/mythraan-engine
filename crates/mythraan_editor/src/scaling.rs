use mythraan_ecs::{Entity, World};
use mythraan_math::{glam::Vec2, transform::Transform};
use mythraan_runtime::StudioView;

use crate::{
    commands::DragTransform,
    translation::{self, Axis, HANDLE_LENGTH, Handle},
};

pub(super) const MIN_SCALE: f32 = 0.001;
pub(super) const MAX_SCALE: f32 = 1000.0;
pub(super) const TIP_SIZE: f32 = 9.0;

pub(super) fn handles(view: StudioView, transform: Transform, scale: f32) -> [Option<Handle>; 3] {
    if !transform.rotation.is_normalized()
        || !transform.scale.is_finite()
        || transform.scale.min_element() <= 0.0
    {
        return [None; 3];
    }
    translation::handles_in_basis(view, transform.translation, scale, transform.rotation)
}

pub(super) fn tip(handle: Handle) -> Vec2 {
    handle.origin + handle.direction * HANDLE_LENGTH
}

pub(super) fn hit(handles: [Option<Handle>; 3], pointer: Vec2) -> Option<Handle> {
    if !pointer.is_finite() {
        return None;
    }
    handles
        .into_iter()
        .flatten()
        .filter_map(|handle| {
            let offset = pointer - tip(handle);
            (offset.abs().max_element() <= TIP_SIZE * 0.5 + 3.0)
                .then_some((offset.length_squared(), handle))
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, handle)| handle)
}

pub(super) struct Drag {
    transform: DragTransform,
    handle: Handle,
    start_distance: f32,
}

impl Drag {
    pub(super) fn begin(
        world: &World,
        entity: Entity,
        view: StudioView,
        scale: f32,
        pointer: Vec2,
    ) -> Option<Self> {
        let transform = DragTransform::begin(world, entity)?;
        let handle = hit(handles(view, transform.start, scale), pointer)?;
        let start_distance = (pointer - handle.origin).dot(handle.direction);
        Some(Self {
            transform,
            handle,
            start_distance,
        })
    }

    pub(super) const fn axis(&self) -> Axis {
        self.handle.axis
    }

    pub(super) fn matches(&self, world: &World, selected: Option<Entity>) -> bool {
        self.transform.matches(world, selected)
    }

    pub(super) fn update(&mut self, world: &mut World, pointer: Vec2) {
        let distance = (pointer - self.handle.origin).dot(self.handle.direction);
        if !distance.is_finite() {
            return;
        }
        if distance == self.start_distance {
            self.transform.apply(world, self.transform.start);
            return;
        }
        let axis = self.axis().index();
        let mut next = self.transform.start;
        // Use the signed screen distance so crossing the pivot shrinks to the minimum.
        let factor = distance / self.start_distance;
        next.scale[axis] = (next.scale[axis] * factor).clamp(MIN_SCALE, MAX_SCALE);
        self.transform.apply(world, next);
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
        glam::{Quat, Vec3},
    };
    use mythraan_runtime::PixelRect;

    fn fixture() -> (World, Entity, StudioView, Transform) {
        let start = Transform {
            translation: Vec3::new(1.0, 1.0, -5.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::new(1.6, 0.4, 2.1),
        };
        let view = StudioView {
            camera: Camera::looking_at(Vec3::new(5.0, 4.0, 1.0), start.translation, 3.0).unwrap(),
            projection: reversed_perspective(60.0_f32.to_radians(), 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [54, 27],
                size: [864, 432],
            },
        };
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, start).unwrap();
        (world, entity, view, start)
    }

    #[test]
    fn rotated_handle_scales_only_the_selected_local_component() {
        let (mut world, entity, view, start) = fixture();
        let scale = 1.5;
        for (index, axis) in Axis::ALL.into_iter().enumerate() {
            let handles = handles(view, start, scale);
            let handle = handles[index].unwrap();
            let point = tip(handle) + handle.direction * 3.0;
            let mut drag = Drag::begin(&world, entity, view, scale, point).unwrap();
            assert!(drag.axis() == axis);
            assert!(hit(handles, handle.origin).is_none());
            drag.update(&mut world, point);
            assert_eq!(world.get::<Transform>(entity), Some(&start));
            let away =
                handle.origin + 2.0 * (point - handle.origin) + handle.direction.perp() * 18.0;
            drag.update(&mut world, away);
            let changed = world.get::<Transform>(entity).unwrap();
            assert!((changed.scale[index] - 2.0 * start.scale[index]).abs() < 1e-5);
            for other in (0..3).filter(|&other| other != index) {
                assert_eq!(changed.scale[other], start.scale[other]);
            }
            assert_eq!(changed.translation, start.translation);
            assert_eq!(changed.rotation, start.rotation);
            drag.cancel(&mut world);
            assert_eq!(world.get::<Transform>(entity), Some(&start));
        }
    }

    #[test]
    fn dragging_past_the_pivot_clamps_and_recovers_without_flipping() {
        let (mut world, entity, view, start) = fixture();
        let axis = handles(view, start, 1.0)[0].unwrap();
        let mut drag = Drag::begin(&world, entity, view, 1.0, tip(axis)).unwrap();
        for distance in [0.0, -25.0, -10_000.0] {
            drag.update(&mut world, axis.origin + axis.direction * distance);
            assert_eq!(world.get::<Transform>(entity).unwrap().scale.x, MIN_SCALE);
        }
        drag.update(&mut world, Vec2::NAN);
        assert_eq!(world.get::<Transform>(entity).unwrap().scale.x, MIN_SCALE);
        drag.update(&mut world, axis.origin + axis.direction * 100_000.0);
        assert_eq!(world.get::<Transform>(entity).unwrap().scale.x, MAX_SCALE);
        drag.update(&mut world, axis.origin + axis.direction * 28.0);
        assert!(
            (world.get::<Transform>(entity).unwrap().scale.x - start.scale.x / 2.0).abs() < 1e-5
        );
        drag.update(&mut world, tip(axis));
        assert_eq!(world.get::<Transform>(entity), Some(&start));
    }
}
