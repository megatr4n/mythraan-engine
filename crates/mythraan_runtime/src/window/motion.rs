use std::time::{Duration, Instant};

use super::{WindowError, scene_error};
use mythraan_ecs::{Changed, QueryMut, Schedule, SystemAccess, World};
use mythraan_math::transform::{GlobalTransform, Transform};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MotionStats {
    pub(crate) update: Duration,
    pub(crate) system: Duration,
    pub(crate) propagate: Duration,
    pub(crate) changed_scan: Duration,
    pub(crate) changed: usize,
}

pub(super) struct Mover {
    pub(super) rest_x: f32,
}

pub(super) fn motion_schedule() -> Schedule {
    let mut schedule = Schedule::new();
    let mut shifted = false;
    schedule.add_system(
        SystemAccess::of::<QueryMut<'_, (&mut Transform, &Mover)>>(),
        move |mut scope, _| {
            shifted = !shifted;
            scope
                .components
                .query_mut::<(&mut Transform, &Mover)>()?
                .for_each(|_, (transform, mover)| {
                    transform.translation.x = mover.rest_x + if shifted { 0.18 } else { 0.0 };
                });
            Ok(())
        },
    );
    schedule
}

pub(super) fn update_motion(
    world: &mut World,
    schedule: &mut Schedule,
) -> Result<MotionStats, WindowError> {
    let start = Instant::now();
    world.advance_change_tick().map_err(scene_error)?;
    let system_started = Instant::now();
    let _ = schedule.run(world).map_err(scene_error)?;
    let propagate_started = Instant::now();
    world.propagate_transforms().map_err(scene_error)?;
    let scan_started = Instant::now();
    let mut changed = 0;
    world
        .query_filtered_mut::<&GlobalTransform, Changed<GlobalTransform>>()
        .map_err(scene_error)?
        .for_each(|_, _| changed += 1);
    Ok(MotionStats {
        update: scan_started.duration_since(start),
        system: propagate_started.duration_since(system_started),
        propagate: scan_started.duration_since(propagate_started),
        changed_scan: scan_started.elapsed(),
        changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_system_only_marks_updated_transforms() {
        let mut world = World::new();
        for i in 0..20 {
            let entity = world.spawn().unwrap();
            world
                .insert(
                    entity,
                    Transform {
                        translation: mythraan_math::glam::Vec3::new(i as f32, 0.5, 0.0),
                        ..Transform::IDENTITY
                    },
                )
                .unwrap();
            if i < 2 {
                world.insert(entity, Mover { rest_x: i as f32 }).unwrap();
            }
        }
        world.propagate_transforms().unwrap();
        let mut schedule = motion_schedule();
        for step in 0..5 {
            let stats = update_motion(&mut world, &mut schedule).unwrap();
            assert_eq!(stats.changed, 2);
            assert!(stats.system + stats.propagate <= stats.update);
            let offset = if step % 2 == 0 { 0.18 } else { 0.0 };
            for (entity, transform) in world.query::<&Transform>() {
                let x = entity.index() as f32;
                assert_eq!(transform.translation.y, 0.5);
                assert_eq!(
                    transform.translation.x,
                    x + if x < 2.0 { offset } else { 0.0 }
                );
            }
        }
    }
}
