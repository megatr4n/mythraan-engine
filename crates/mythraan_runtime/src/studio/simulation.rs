use std::time::Duration;

use mythraan_app::{App, AppError, Time};
use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_physics::{
    BoxGroupError, BoxMotion, BoxPreviewError, FallError, FallingBoxes, Friction, PhysicsPlugin,
    PreviewBodySettings, PreviewGeometry, PreviewMass, PreviewSurface, Restitution,
};
use mythraan_scene::{ScenePhysicsMass, ScenePhysicsSurface};
use thiserror::Error;

use crate::{
    StudioCollider, StudioColliderRole, StudioPreviewControl, StudioSimulationUnavailable,
    StudioTarget,
    studio_edit::{StudioId, StudioName},
    studio_simulation::{box_pose, preview_shape},
    validate_studio_collider,
};

#[cfg(test)]
mod capsule_tests;

#[cfg(test)]
mod imported_tests;

#[cfg(test)]
mod mass_tests;

#[cfg(test)]
mod sphere_tests;

#[cfg(test)]
mod tests;

fn authored_surface(world: &World, entity: Entity) -> Option<PreviewSurface> {
    let surface = world.get::<ScenePhysicsSurface>(entity)?;
    Some(PreviewSurface {
        friction: Friction::new(surface.friction())?,
        restitution: Restitution::new(surface.restitution())?,
    })
}

#[derive(Debug, Error)]
pub(super) enum SimulationError {
    #[error("Leave Walk Mode before starting simulation.")]
    Walking,
    #[error("{prop}: {reason}")]
    Selection {
        prop: String,
        reason: StudioSimulationUnavailable,
    },
    #[error("{first} and {second} already overlap. Separate them before starting simulation.")]
    Overlap { first: String, second: String },
    #[error("{0} has conflicting simulation roles.")]
    MixedRoles(String),
    #[error("{0} must be a built-in static participant to start a lift preview.")]
    InvalidLift(String),
    #[error(transparent)]
    Group(#[from] BoxPreviewError),
    #[error("The simulated object is no longer in the active scene.")]
    StaleTarget,
    #[error("The simulation lost its body state or clock.")]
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
    body_pose: Transform,
    motion: BoxMotion,
    shape: PreviewGeometry,
}

impl AuthoredPose {
    fn capture(world: &World, entity: Entity, motion: BoxMotion) -> Result<Self, SimulationError> {
        Ok(Self {
            entity,
            motion,
            shape: preview_shape(world, entity),
            target: StudioTarget::capture(world, entity).ok_or(SimulationError::StaleTarget)?,
            body_pose: box_pose(world, entity, motion).map_err(|reason| {
                SimulationError::Selection {
                    prop: prop_name(world, entity).to_owned(),
                    reason,
                }
            })?,
            transform: *world
                .get::<Transform>(entity)
                .ok_or(SimulationError::StaleTarget)?,
        })
    }

    fn is_live(&self, world: &World) -> bool {
        self.target.belongs_to(world) && world.get::<Transform>(self.entity).is_some()
    }

    fn apply(&self, world: &mut World, transform: Transform) -> Result<(), SimulationError> {
        if !self.is_live(world) {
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

fn prop_name(world: &World, entity: Entity) -> &str {
    world
        .get::<StudioName>(entity)
        .map_or("Prop", |name| name.0.as_str())
}

fn capture_group(
    world: &World,
    entities: impl IntoIterator<Item = (Entity, BoxMotion)>,
) -> Result<Vec<AuthoredPose>, SimulationError> {
    let mut authored: Vec<_> = entities
        .into_iter()
        .map(|(entity, motion)| AuthoredPose::capture(world, entity, motion))
        .collect::<Result<_, _>>()?;
    authored.sort_unstable_by_key(|pose| world.get::<StudioId>(pose.entity).map(|id| id.local));
    for pair in authored.windows(2) {
        if let [first, second] = pair
            && first.entity == second.entity
            && first.motion != second.motion
        {
            return Err(SimulationError::MixedRoles(
                prop_name(world, first.entity).to_owned(),
            ));
        }
    }
    authored.dedup_by_key(|pose| pose.entity);
    Ok(authored)
}

fn lift_slot(
    world: &World,
    authored: &[AuthoredPose],
    lift: Entity,
) -> Result<usize, SimulationError> {
    authored
        .iter()
        .position(|pose| {
            pose.entity == lift
                && pose.motion == BoxMotion::Static
                && validate_studio_collider(world, lift, StudioColliderRole::Lift).is_ok()
        })
        .ok_or_else(|| SimulationError::InvalidLift(prop_name(world, lift).to_owned()))
}

struct Session {
    authored: Vec<AuthoredPose>,
    samples: Vec<(usize, Transform)>,
    app: App,
    lift_index: Option<usize>,
    paused: bool,
    displayed_step: Option<u64>,
}

impl Session {
    fn update(
        &mut self,
        world: &mut World,
        control: Option<StudioPreviewControl>,
        elapsed: Duration,
    ) -> Result<(), SimulationError> {
        if self.authored.iter().any(|pose| !pose.is_live(world)) {
            return Err(SimulationError::StaleTarget);
        }
        match control {
            Some(StudioPreviewControl::Pause) => {
                self.paused = true;
                return Ok(());
            }
            Some(StudioPreviewControl::Resume) if self.paused => {
                self.paused = false;
                return Ok(());
            }
            Some(StudioPreviewControl::Step) if self.paused => {
                self.app.step_fixed()?;
                self.displayed_step = Some(self.time()?.fixed_ticks());
                return self.publish(world, 1.0);
            }
            _ if self.paused => return Ok(()),
            _ => {}
        }
        self.app.update(elapsed)?;
        let time = self.time()?;
        // The current solver pose is already visible after a manual step.
        if self.displayed_step == Some(time.fixed_ticks()) {
            return Ok(());
        }
        self.displayed_step = None;
        self.publish(world, time.interpolation_alpha() as f32)
    }

    fn time(&self) -> Result<Time, SimulationError> {
        self.app
            .world()
            .resources()
            .get::<Time>()
            .copied()
            .ok_or(SimulationError::MissingState)
    }

    fn publish(&mut self, world: &mut World, alpha: f32) -> Result<(), SimulationError> {
        let bodies = self
            .app
            .world()
            .resources()
            .get::<FallingBoxes>()
            .ok_or(SimulationError::MissingState)?;
        self.samples.clear();
        for (index, authored) in self.authored.iter().enumerate() {
            if authored.motion == BoxMotion::Dynamic || self.lift_index == Some(index) {
                self.samples.push((index, bodies.pose(index, alpha)?));
            }
        }
        for &(index, sample) in &self.samples {
            self.authored
                .get(index)
                .ok_or(SimulationError::MissingState)?
                .apply(world, sample)?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Simulation(Option<Session>);

impl Simulation {
    pub(super) fn active(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn paused(&self) -> bool {
        self.0.as_ref().is_some_and(|session| session.paused)
    }

    pub(super) fn colliders(&self, world: &World) -> Option<Vec<StudioCollider>> {
        let session = self.0.as_ref()?;
        Some(
            session
                .authored
                .iter()
                .enumerate()
                .filter_map(|(index, authored)| {
                    if !authored.is_live(world) || authored.shape != PreviewGeometry::Cuboid {
                        return None;
                    }
                    let role = match authored.motion {
                        BoxMotion::Dynamic => StudioColliderRole::Dynamic,
                        BoxMotion::Static if session.lift_index == Some(index) => {
                            StudioColliderRole::Lift
                        }
                        BoxMotion::Static => StudioColliderRole::Static,
                    };
                    let mut shape = authored.motion.cuboid(authored.body_pose).ok()?;
                    if role != StudioColliderRole::Static {
                        let rendered = world.get::<Transform>(authored.entity)?;
                        shape.center = rendered.translation;
                        shape.rotation = rendered.rotation;
                    }
                    Some(StudioCollider {
                        entity: authored.entity,
                        shape,
                        role,
                    })
                })
                .collect(),
        )
    }

    #[cfg(test)]
    pub(super) fn start(
        &mut self,
        world: &World,
        entities: impl IntoIterator<Item = (Entity, BoxMotion)>,
        walking: bool,
    ) -> Result<(), SimulationError> {
        self.start_preview(
            world,
            entities,
            None,
            walking,
            |_| PreviewSurface::default(),
            |_| None,
        )
    }

    #[cfg(test)]
    pub(super) fn start_lift(
        &mut self,
        world: &World,
        entities: impl IntoIterator<Item = (Entity, BoxMotion)>,
        lift: Entity,
        walking: bool,
    ) -> Result<(), SimulationError> {
        self.start_preview(
            world,
            entities,
            Some(lift),
            walking,
            |_| PreviewSurface::default(),
            |_| None,
        )
    }

    pub(super) fn start_preview(
        &mut self,
        world: &World,
        entities: impl IntoIterator<Item = (Entity, BoxMotion)>,
        lift: Option<Entity>,
        walking: bool,
        surface_for: impl Fn(Entity) -> PreviewSurface,
        mass_for: impl Fn(Entity) -> Option<PreviewMass>,
    ) -> Result<(), SimulationError> {
        if walking {
            return Err(SimulationError::Walking);
        }
        if self.active() {
            return Ok(());
        }
        let authored = capture_group(world, entities)?;
        let lift_index = lift
            .map(|entity| lift_slot(world, &authored, entity))
            .transpose()?;
        let inputs: Vec<_> = authored
            .iter()
            .map(|pose| {
                let settings = if pose.motion == BoxMotion::Dynamic {
                    PreviewBodySettings {
                        surface: authored_surface(world, pose.entity)
                            .unwrap_or_else(|| surface_for(pose.entity)),
                        mass: if pose.shape == PreviewGeometry::Cuboid {
                            world
                                .get::<ScenePhysicsMass>(pose.entity)
                                .and_then(|mass| PreviewMass::new(mass.kilograms()))
                                .or_else(|| mass_for(pose.entity))
                        } else {
                            None
                        },
                    }
                } else {
                    PreviewBodySettings::default()
                };
                (pose.body_pose, pose.motion, settings, pose.shape)
            })
            .collect();
        let bodies = FallingBoxes::with_geometry(&inputs, lift_index).map_err(|error| {
            let name = |index| {
                authored
                    .get(index)
                    .map(|pose: &AuthoredPose| prop_name(world, pose.entity))
            };
            match error {
                BoxPreviewError::Group(BoxGroupError::Overlap { first, second }) => {
                    SimulationError::Overlap {
                        first: name(first).unwrap_or("Prop").to_owned(),
                        second: name(second).unwrap_or("Prop").to_owned(),
                    }
                }
                BoxPreviewError::Group(BoxGroupError::InvalidBox { index, source }) => {
                    SimulationError::Selection {
                        prop: name(index).unwrap_or("Prop").to_owned(),
                        reason: source.into(),
                    }
                }
                _ => SimulationError::Group(error),
            }
        })?;
        let mut app = App::new();
        app.insert_resource(bodies).add_plugin(PhysicsPlugin);
        let samples = Vec::with_capacity(authored.len());
        self.0 = Some(Session {
            authored,
            samples,
            app,
            lift_index,
            paused: false,
            displayed_step: None,
        });
        Ok(())
    }

    pub(super) fn stop(&mut self, world: &mut World) {
        if let Some(session) = self.0.take() {
            for (index, authored) in session.authored.into_iter().enumerate() {
                if authored.motion == BoxMotion::Dynamic || session.lift_index == Some(index) {
                    authored.restore(world);
                }
            }
        }
    }

    pub(super) fn advance(
        &mut self,
        world: &mut World,
        elapsed: Duration,
    ) -> Result<(), SimulationError> {
        self.update(world, None, elapsed)
    }

    pub(super) fn control(
        &mut self,
        world: &mut World,
        control: StudioPreviewControl,
        elapsed: Duration,
    ) -> Result<(), SimulationError> {
        self.update(world, Some(control), elapsed)
    }

    fn update(
        &mut self,
        world: &mut World,
        control: Option<StudioPreviewControl>,
        elapsed: Duration,
    ) -> Result<(), SimulationError> {
        if let Some(session) = &mut self.0
            && let Err(error) = session.update(world, control, elapsed)
        {
            self.stop(world);
            return Err(error);
        }
        Ok(())
    }
}
