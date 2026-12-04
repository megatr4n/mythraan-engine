use mythraan_ecs::{Schedule, World};
use mythraan_math::{aabb::Aabb, camera::Camera, glam::Vec3, transform::Transform};
use mythraan_render::{
    Renderer,
    scene::{Material, Mesh, SceneRenderer, SceneResources, ShadowMap},
};
use winit::window::Window;

use super::WindowError;

/// Settings for the ground and cube-grid example.
#[derive(Clone, Copy, Debug)]
pub struct GridSettings {
    /// Selects off, hard, or nine-tap directional shadows for an explicit benchmark.
    pub shadows: Option<mythraan_render::scene::ShadowFilter>,
    /// Overrides the viewer's automatic shadow map selection.
    pub shadow_map: Option<ShadowMap>,
    /// Select PCF where supported for interactive scene viewing.
    pub automatic_shadows: bool,
    /// Sample drained-queue shadow-only and empty submissions for diagnostics.
    pub shadow_replay: bool,
    /// Object count including the ground.
    pub objects: usize,
    /// Use sixteen mesh/material pairs, counting the ground.
    pub mixed_batches: bool,
    /// Advance a fixed ten percent of the object's transforms every frame.
    pub motion: bool,
    /// Enables experimental partial uploads. Full uploads are the default.
    #[doc(hidden)]
    pub partial_uploads: bool,
}

impl Default for GridSettings {
    fn default() -> Self {
        Self {
            objects: 100,
            shadows: None,
            shadow_map: None,
            automatic_shadows: true,
            shadow_replay: false,
            mixed_batches: false,
            motion: false,
            partial_uploads: false,
        }
    }
}

pub(super) struct TestScene {
    pub(super) scene: SceneRenderer,
    pub(super) world: World,
    pub(super) camera: Camera,
    pub(super) partial_uploads: bool,
    motion: Option<Schedule>,
}

#[path = "motion.rs"]
mod motion;
pub(super) use motion::MotionStats;
use motion::{Mover, motion_schedule, update_motion};

impl TestScene {
    pub(super) async fn new(
        renderer: &mut Renderer<Window>,
        settings: GridSettings,
    ) -> Result<Self, WindowError> {
        if settings.objects == 0 {
            return Err(WindowError::Scene(
                "the grid requires a ground object".into(),
            ));
        }
        let mut resources = SceneResources::default();
        let ground = resources.insert_mesh(ground_mesh());
        let surface = resources.insert_material(Material {
            base: [0.31, 0.30, 0.29, 1.0],
        });
        let cube = resources.insert_mesh(Mesh::unit_cube());
        let materials: Vec<_> = (0..if settings.mixed_batches { 15 } else { 1 })
            .map(|i| {
                let tint = i as f32 / 14.0;
                resources.insert_material(Material {
                    base: [
                        0.44 - 0.20 * tint,
                        0.38 + 0.10 * tint,
                        0.33 + 0.12 * tint,
                        1.0,
                    ],
                })
            })
            .collect();

        let mut world = World::new();
        let side = (settings.objects - 1).isqrt().max(1);
        let columns = if side * side < settings.objects - 1 {
            side + 1
        } else {
            side
        };
        let rows = (settings.objects - 1).div_ceil(columns).max(1);
        let spacing = 1.65;
        let span = columns.max(rows) as f32 * spacing;
        let base = world.spawn().map_err(scene_error)?;
        world.insert(base, ground).map_err(scene_error)?;
        world.insert(base, surface).map_err(scene_error)?;
        world
            .insert(
                base,
                Transform {
                    scale: Vec3::new(span + 2.0, 1.0, span + 2.0),
                    ..Transform::IDENTITY
                },
            )
            .map_err(scene_error)?;
        for i in 0..settings.objects - 1 {
            let x = (i % columns) as f32 - (columns - 1) as f32 * 0.5;
            let z = (i / columns) as f32 - (rows - 1) as f32 * 0.5;
            let material = materials
                .get(i % materials.len())
                .ok_or_else(|| WindowError::Scene("missing grid material".into()))?;
            let x = x * spacing;
            let entity = world.spawn().map_err(scene_error)?;
            world.insert(entity, cube.clone()).map_err(scene_error)?;
            if settings.motion && i < settings.objects / 10 {
                world
                    .insert(entity, Mover { rest_x: x })
                    .map_err(scene_error)?;
            }
            world
                .insert(entity, material.clone())
                .map_err(scene_error)?;
            world
                .insert(
                    entity,
                    Transform {
                        translation: Vec3::new(x, 0.5, z * spacing),
                        ..Transform::IDENTITY
                    },
                )
                .map_err(scene_error)?;
        }
        world.propagate_transforms().map_err(scene_error)?;
        let eye = Vec3::new(0.60, 1.05, 0.90) * (span + 1.0);
        let camera = Camera::looking_at(eye, Vec3::ZERO, 3.0)
            .ok_or_else(|| WindowError::Scene("invalid grid camera".into()))?;
        let mut scene = renderer.prepare_scene(resources).await?;
        if settings.automatic_shadows || settings.shadows.is_some() || settings.shadow_map.is_some()
        {
            // Maximum forward distance of the axis-aligned grid bounds, plus one metre.
            let forward = camera.orientation() * Vec3::NEG_Z;
            let half = (span + 2.0) * 0.5;
            let distance = (Vec3::Y * 0.5 - eye).dot(forward)
                + forward.abs().dot(Vec3::new(half, 0.5, half))
                + 1.0;
            if renderer
                .configure_scene_shadows(
                    &mut scene,
                    settings.shadow_map.unwrap_or_default(),
                    f64::from(distance),
                    settings.shadows.is_some() || settings.shadow_map.is_some(),
                )
                .await?
            {
                if let Some(filter) = settings.shadows {
                    scene.set_shadow_filter(filter, 2.5)?;
                }
                scene.measure_shadow_replay(settings.shadow_replay);
            }
        }
        eprintln!(
            "scene_objects={} camera_eye={:?} mixed_batches={}",
            settings.objects,
            eye.to_array(),
            settings.mixed_batches
        );
        Ok(Self {
            scene,
            world,
            camera,
            partial_uploads: settings.partial_uploads,
            motion: settings.motion.then(motion_schedule),
        })
    }
    pub(super) fn update(&mut self) -> Result<MotionStats, WindowError> {
        let Some(schedule) = &mut self.motion else {
            return Ok(MotionStats::default());
        };
        update_motion(&mut self.world, schedule)
    }
}

fn scene_error(error: impl std::fmt::Display) -> WindowError {
    WindowError::Scene(error.to_string())
}

fn ground_mesh() -> Mesh {
    let vertices = [
        [-0.5_f32, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 0.0],
        [0.5, 0.0, 0.5, 0.0, 1.0, 0.0, 1.0, 0.0],
        [0.5, 0.0, -0.5, 0.0, 1.0, 0.0, 1.0, 1.0],
        [-0.5, 0.0, -0.5, 0.0, 1.0, 0.0, 0.0, 1.0],
    ];
    Mesh {
        vertices: vertices
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect(),
        indices: [0u16, 1, 2, 0, 2, 3]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
        bounds: Aabb {
            min: Vec3::new(-0.5, 0.0, -0.5),
            max: Vec3::new(0.5, 0.0, 0.5),
        },
    }
}
