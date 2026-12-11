use mythraan_app::{App, Plugin, Stage};
use mythraan_ecs::prelude::{ResMut, SystemAccess};

use crate::{FallingBox, FallingCube};

/// Steps installed [`FallingCube`] and [`FallingBox`] resources in `FixedUpdate`.
pub struct PhysicsPlugin;

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        if let Some(schedule) = app.schedule_mut(Stage::FixedUpdate) {
            schedule.add_system(
                SystemAccess::of::<ResMut<'_, FallingCube>>(),
                |mut scope, _| {
                    if let Some(mut simulation) = scope.resources.get_mut::<FallingCube>()? {
                        simulation.step();
                    }
                    Ok(())
                },
            );
            schedule.add_system(
                SystemAccess::of::<ResMut<'_, FallingBox>>(),
                |mut scope, _| {
                    if let Some(mut simulation) = scope.resources.get_mut::<FallingBox>()? {
                        simulation.step();
                    }
                    Ok(())
                },
            );
        }
    }
}
