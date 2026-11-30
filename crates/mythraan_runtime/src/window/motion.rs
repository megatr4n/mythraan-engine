use std::time::{Duration, Instant};

use super::{WindowError, scene_error};
use mythraan_ecs::{Changed, QueryMut, Schedule, SystemAccess, World};
use mythraan_math::transform::{GlobalTransform, Transform};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MotionStats {
    pub(crate) update: Duration,
    pub(crate) changed_scan: Duration,
    pub(crate) changed: usize,
}

pub(super) struct Mover;

pub(super) fn motion_schedule() -> Schedule {
    let mut schedule = Schedule::new();
    let mut raise = false;
    schedule.add_system(
        SystemAccess::of::<QueryMut<'_, (&mut Transform, &Mover)>>(),
        move |mut scope, _| {
            raise = !raise;
            scope
                .components
                .query_mut::<(&mut Transform, &Mover)>()?
                .for_each(|_, (transform, _)| {
                    transform.translation.y = if raise { 0.68 } else { 0.5 };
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
    let _ = schedule.run(world).map_err(scene_error)?;
    world.propagate_transforms().map_err(scene_error)?;
    let update = start.elapsed();
    let start = Instant::now();
    let mut changed = 0;
    world
        .query_filtered_mut::<&GlobalTransform, Changed<GlobalTransform>>()
        .map_err(scene_error)?
        .for_each(|_, _| changed += 1);
    Ok(MotionStats {
        update,
        changed_scan: start.elapsed(),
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
            world.insert(entity, Transform::IDENTITY).unwrap();
            if i < 2 {
                world.insert(entity, Mover).unwrap();
            }
        }
        world.propagate_transforms().unwrap();
        let mut schedule = motion_schedule();
        for _ in 0..5 {
            assert_eq!(update_motion(&mut world, &mut schedule).unwrap().changed, 2);
        }
    }
}
