use std::time::Duration;

use mythraan_app::{App, AppError, Time};
use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_physics::{FallError, FallingCube, PhysicsPlugin};
use thiserror::Error;

use crate::{StudioTarget, studio_simulation::cube_pose};

#[cfg(test)]
mod tests;

#[derive(Debug, Error)]
pub(super) enum SimulationError {
    #[error("Leave Walk Mode before starting simulation.")]
    Walking,
    #[error("Select a built-in upright cube with uniform scale on or above the floor.")]
    InvalidSelection,
    #[error("The simulated cube is no longer in the active scene.")]
    StaleTarget,
    #[error("The simulation lost its cube state or clock.")]
    MissingState,
    #[error(transparent)]
    Physics(#[from] FallError),
    #[error(transparent)]
    Frame(#[from] AppError),
}

struct AuthoredPose {
    entity: Entity,
    target: StudioTarget,
    transform: Transform,
}

impl AuthoredPose {
    fn capture(world: &World, entity: Entity) -> Option<Self> {
        Some(Self {
            entity,
            target: StudioTarget::capture(world, entity)?,
            transform: cube_pose(world, entity)?,
        })
    }

    fn apply(&self, world: &mut World, transform: Transform) -> Result<(), SimulationError> {
        if !self.target.belongs_to(world) {
            return Err(SimulationError::StaleTarget);
        }
        if world.get::<Transform>(self.entity) != Some(&transform) {
            *world
                .get_mut::<Transform>(self.entity)
                .ok_or(SimulationError::StaleTarget)? = transform;
        }
        Ok(())
    }

    fn restore(&self, world: &mut World) {
        // If the original entity disappeared, its replacement must keep its own transform.
        let _ = self.apply(world, self.transform);
    }
}

struct Session {
    authored: AuthoredPose,
    app: App,
}

impl Session {
    fn advance(&mut self, world: &mut World, elapsed: Duration) -> Result<(), SimulationError> {
        self.app.update(elapsed)?;
        let resources = self.app.world().resources();
        let time = resources
            .get::<Time>()
            .ok_or(SimulationError::MissingState)?;
        let cube = resources
            .get::<FallingCube>()
            .ok_or(SimulationError::MissingState)?;
        self.authored
            .apply(world, cube.pose(time.interpolation_alpha() as f32)?)
    }
}

#[derive(Default)]
pub(super) struct Simulation(Option<Session>);

impl Simulation {
    pub(super) fn active(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn start(
        &mut self,
        world: &World,
        entity: Entity,
        walking: bool,
    ) -> Result<(), SimulationError> {
        if walking {
            return Err(SimulationError::Walking);
        }
        if self.active() {
            return Ok(());
        }
        let authored =
            AuthoredPose::capture(world, entity).ok_or(SimulationError::InvalidSelection)?;
        let mut app = App::new();
        app.insert_resource(FallingCube::new(authored.transform)?)
            .add_plugin(PhysicsPlugin);
        self.0 = Some(Session { authored, app });
        Ok(())
    }

    pub(super) fn stop(&mut self, world: &mut World) {
        if let Some(session) = self.0.take() {
            session.authored.restore(world);
        }
    }

    pub(super) fn advance(
        &mut self,
        world: &mut World,
        elapsed: Duration,
    ) -> Result<(), SimulationError> {
        if let Some(session) = &mut self.0
            && let Err(error) = session.advance(world, elapsed)
        {
            self.stop(world);
            return Err(error);
        }
        Ok(())
    }
}
