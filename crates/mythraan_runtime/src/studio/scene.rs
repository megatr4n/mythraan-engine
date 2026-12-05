use std::{error::Error, io};

use mythraan_ecs::{Entity, QueryMut, Res, Schedule, SystemAccess, World};
use mythraan_math::{
    camera::Camera,
    color::Color,
    glam::{Quat, Vec2, Vec3},
    transform::Transform,
};
use mythraan_render::scene::{Material, MaterialRef, Mesh, MeshRef, SceneResources};

use crate::{
    StudioProp,
    studio_edit::{StudioId, StudioName},
};

const STUDIO_EYE: Vec3 = Vec3::new(6.0, 4.8, 9.0);
const STUDIO_TARGET: Vec3 = Vec3::new(0.0, 1.4, 0.0);

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Courtyard,
    Studio(Daylight),
    Editor,
    LayoutPreview,
}

impl Mode {
    pub(super) fn setup(self) -> Result<(World, SceneResources, Camera), Box<dyn Error>> {
        let (world, resources, camera) = match self {
            Self::Courtyard => {
                let (world, resources) = build()?;
                (world, resources, camera())
            }
            Self::Studio(_) | Self::Editor | Self::LayoutPreview => {
                let srgb = match self {
                    Self::Editor | Self::LayoutPreview => [0x9a; 3],
                    _ => [213, 206, 194],
                };
                let (world, resources) = studio(srgb)?;
                let camera = Camera::looking_at(STUDIO_EYE, STUDIO_TARGET, 3.0)
                    .ok_or_else(|| io::Error::other("invalid studio camera"));
                (world, resources, camera)
            }
        };
        Ok((world, resources, camera?))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Daylight {
    Low,
    Side,
}

impl Daylight {
    pub(super) fn direction(self) -> Vec3 {
        let (azimuth, elevation) = match self {
            Self::Low => (12.0_f32, 8.5_f32),
            Self::Side => (117.0, 35.0),
        };
        let forward = (STUDIO_TARGET - STUDIO_EYE).with_y(0.0).normalize();
        let right = forward.cross(Vec3::Y);
        let (side, ahead) = azimuth.to_radians().sin_cos();
        let (rise, spread) = elevation.to_radians().sin_cos();
        (forward * ahead + right * side) * spread + Vec3::Y * rise
    }
}

pub(super) struct StudioProps {
    mesh: MeshRef,
    material: MaterialRef,
    next: [u32; 3],
    placed: u32,
    next_id: u64,
}

impl StudioProps {
    pub(super) fn new(world: &mut World) -> Result<Self, Box<dyn Error>> {
        let (mesh, material) = world
            .query::<(&MeshRef, &MaterialRef)>()
            .next()
            .map(|(_, (mesh, material))| (mesh.clone(), material.clone()))
            .ok_or_else(|| io::Error::other("missing studio prop template"))?;
        let mut entities: Vec<_> = world
            .query::<&StudioName>()
            .map(|(entity, _)| entity)
            .collect();
        entities.sort_unstable_by_key(|entity| entity.index());
        let next_id = entities.len() as u64 + 1;
        for (offset, entity) in entities.into_iter().enumerate() {
            world.insert(entity, StudioId(offset as u64 + 1))?;
        }
        Ok(Self {
            mesh,
            material,
            next: [1; 3],
            placed: 0,
            next_id,
        })
    }

    pub(super) fn objects(world: &World) -> Vec<(Entity, String)> {
        let mut objects: Vec<_> = world.query::<(&StudioId, &StudioName)>().collect();
        objects.sort_unstable_by_key(|(_, (id, _))| id.0);
        objects
            .into_iter()
            .map(|(entity, (_, name))| (entity, name.0.clone()))
            .collect()
    }

    pub(super) fn add(
        &mut self,
        world: &mut World,
        prop: StudioProp,
    ) -> Result<(Entity, String), Box<dyn Error>> {
        let (label, suffix, size) = match prop {
            StudioProp::Cube => ("Cube", &mut self.next[0], Vec3::ONE),
            StudioProp::Wall => ("Wall", &mut self.next[1], Vec3::new(1.8, 1.4, 0.3)),
            StudioProp::Pillar => ("Pillar", &mut self.next[2], Vec3::new(0.55, 2.1, 0.55)),
        };
        let next = suffix
            .checked_add(1)
            .ok_or_else(|| io::Error::other("studio object names exhausted"))?;
        let placed = self
            .placed
            .checked_add(1)
            .ok_or_else(|| io::Error::other("studio object slots exhausted"))?;
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("studio object identifiers exhausted"))?;
        let base = Vec3::new(
            -3.3 + 2.2 * (self.placed % 4) as f32,
            0.0,
            3.3 + 2.2 * (self.placed / 4) as f32,
        );
        let name = format!("{label} {suffix}");
        let entity = block(world, &self.mesh, &self.material, base, size)?;
        if let Err(error) = world
            .insert(entity, StudioName(name.clone()))
            .and_then(|_| world.insert(entity, StudioId(self.next_id)))
        {
            world.despawn(entity);
            return Err(error.into());
        }
        *suffix = next;
        self.placed = placed;
        self.next_id = next_id;
        Ok((entity, name))
    }
}

fn studio(srgb: [u8; 3]) -> Result<(World, SceneResources), Box<dyn Error>> {
    let mut resources = SceneResources::default();
    let mesh = resources.insert_mesh(Mesh::unit_cube());
    let [r, g, b] = srgb.map(|byte| f32::from(byte) / 255.0);
    let neutral = resources.insert_material(Material {
        base: Color::from_srgba([r, g, b, 1.0]).to_linear_rgba(),
    });
    let mut world = World::new();
    for (name, x, z, size) in [
        ("Platform", -2.7, 1.8, Vec3::new(1.90, 0.24, 1.22)),
        ("Pillar", -1.7, -2.1, Vec3::new(0.65, 2.05, 0.65)),
        ("Wall", 1.75, -1.45, Vec3::new(1.86, 1.17, 0.44)),
    ] {
        let entity = block(&mut world, &mesh, &neutral, Vec3::new(x, 0.0, z), size)?;
        world.insert(entity, StudioName(name.to_owned()))?;
    }
    let crate_entity = block(
        &mut world,
        &mesh,
        &neutral,
        Vec3::new(1.75, 0.0, 1.45),
        Vec3::new(0.94, 0.82, 0.92),
    )?;
    world.insert(crate_entity, StudioName("Crate".to_owned()))?;
    world
        .get_mut::<Transform>(crate_entity)
        .ok_or_else(|| io::Error::other("missing studio crate transform"))?
        .rotation = Quat::from_rotation_y((-24.0_f32).to_radians());
    world.propagate_transforms()?;
    Ok((world, resources))
}

pub(super) fn camera() -> Result<Camera, io::Error> {
    Camera::looking_at(Vec3::new(0.0, 1.65, 8.0), Vec3::new(0.0, 1.25, 0.0), 3.0)
        .ok_or_else(|| io::Error::other("invalid walkthrough camera"))
}

pub(super) fn walk(camera: &mut Camera, movement: Vec2, look: Vec2, seconds: f32, sprint: bool) {
    camera.step(Vec2::ZERO, look, 0.0);
    if movement == Vec2::ZERO {
        return;
    }
    let view = camera.orientation() * Vec3::NEG_Z;
    let forward = Vec3::new(view.x, 0.0, view.z).normalize();
    let right = forward.cross(Vec3::Y);
    let input = movement.clamp_length_max(1.0);
    let speed = if sprint { 6.0 } else { 3.0 };
    let eye = camera.position() + (right * input.x + forward * input.y) * (speed * seconds);
    if let Some(walked) = Camera::looking_at(eye, eye + view, speed) {
        *camera = walked;
    }
}

pub(super) fn build() -> Result<(World, SceneResources), Box<dyn Error>> {
    let mut resources = SceneResources::default();
    let cube = resources.insert_mesh(Mesh::unit_cube());
    let stone = resources.insert_material(Material {
        base: [0.31, 0.30, 0.29, 1.0],
    });
    let sand = resources.insert_material(Material {
        base: [0.44, 0.38, 0.33, 1.0],
    });
    let teal = resources.insert_material(Material {
        base: [0.24, 0.48, 0.45, 1.0],
    });
    let terracotta = resources.insert_material(Material {
        base: [0.72, 0.04, 0.06, 1.0],
    });
    let mut world = World::new();
    let mut place = |material, base, size| {
        block(
            &mut world,
            &cube,
            material,
            Vec3::from(base),
            Vec3::from(size),
        )
    };
    place(&terracotta, [1.3, 0.0, 4.0], [0.45; 3])?;
    for side in [-1.0, 1.0] {
        for (z, height) in [(4.5, 2.1), (0.5, 2.7), (-3.5, 2.4), (-7.5, 3.1)] {
            place(&sand, [side * 3.2, 0.0, z], [0.55, height, 0.60])?;
        }
        for z in [-5.6, 0.5] {
            place(&stone, [side * 6.6, 0.0, z], [0.48, 2.2, 3.2])?;
        }
    }
    for (x, height) in [(-4.5, 2.3), (0.0, 1.6), (4.5, 2.8)] {
        place(&sand, [x, 0.0, -9.5], [3.2, height, 0.58])?;
    }
    let piles = [
        (-4.8, 3.0),
        (4.6, 2.2),
        (-2.0, -1.8),
        (4.8, -4.0),
        (-4.7, -6.5),
    ];
    for (x, z) in piles {
        place(&teal, [x, 0.0, z], [1.15, 0.95, 0.80])?;
        place(&sand, [x + 0.85, 0.0, z + 0.59], [0.48, 0.66, 0.52])?;
        place(&terracotta, [x - 0.60, 0.0, z + 0.85], [0.46, 0.49, 0.45])?;
    }
    for (x, z, phase) in [
        (-1.8, 2.5, 0.0),
        (1.9, 0.1, 1.0),
        (-1.8, -3.6, 2.0),
        (3.3, -5.0, 3.0),
    ] {
        let entity = block(
            &mut world,
            &cube,
            &teal,
            Vec3::new(x + 0.65 * f32::sin(phase), 0.0, z),
            Vec3::new(0.56, 0.70, 0.56),
        )?;
        world.insert(entity, Sweep { x, phase })?;
    }
    world.propagate_transforms()?;
    Ok((world, resources))
}

struct Sweep {
    x: f32,
    phase: f32,
}

struct Clock(f32);

pub(super) fn motion(world: &mut World) -> Schedule {
    world.resources_mut().insert(Clock(0.0));
    let mut schedule = Schedule::new();
    schedule.add_system(
        SystemAccess::of::<(Res<'_, Clock>, QueryMut<'_, (&mut Transform, &Sweep)>)>(),
        |mut scope, _| {
            if let Some(clock) = scope.resources.get::<Clock>()? {
                scope
                    .components
                    .query_mut::<(&mut Transform, &Sweep)>()?
                    .for_each(|_, (transform, sweep)| {
                        transform.translation.x = sweep.x + 0.65 * (clock.0 + sweep.phase).sin();
                    });
            }
            Ok(())
        },
    );
    schedule
}

pub(super) fn advance(
    world: &mut World,
    motion: &mut Schedule,
    seconds: f32,
) -> Result<(), Box<dyn Error>> {
    let clock = world
        .resources_mut()
        .get_mut::<Clock>()
        .ok_or_else(|| io::Error::other("missing walkthrough clock"))?;
    clock.0 = (clock.0 + seconds).rem_euclid(std::f32::consts::TAU);
    world.advance_change_tick()?;
    motion.run(world)?;
    world.propagate_transforms()?;
    Ok(())
}

fn block(
    world: &mut World,
    mesh: &MeshRef,
    material: &MaterialRef,
    base: Vec3,
    size: Vec3,
) -> Result<Entity, Box<dyn Error>> {
    let entity = world.spawn()?;
    let result = (|| -> Result<(), Box<dyn Error>> {
        world.insert(entity, mesh.clone())?;
        world.insert(entity, material.clone())?;
        world.insert(
            entity,
            Transform {
                translation: base + Vec3::Y * (0.5 * size.y),
                scale: size,
                ..Transform::IDENTITY
            },
        )?;
        Ok(())
    })();
    if result.is_err() {
        world.despawn(entity);
    }
    result.map(|()| entity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::transform::GlobalTransform;

    #[test]
    fn studio_commands_create_grounds_props_with_unique_live_names() {
        let (mut world, resources, _) = Mode::Editor.setup().unwrap();
        let mut props = StudioProps::new(&mut world).unwrap();
        for (kind, name, scale) in [
            (StudioProp::Cube, "Cube 1", Vec3::ONE),
            (StudioProp::Wall, "Wall 1", Vec3::new(1.8, 1.4, 0.3)),
            (StudioProp::Pillar, "Pillar 1", Vec3::new(0.55, 2.1, 0.55)),
            (StudioProp::Cube, "Cube 2", Vec3::ONE),
        ] {
            let (entity, label) = props.add(&mut world, kind).unwrap();
            assert_eq!(label, name);
            assert_eq!(world.get::<StudioName>(entity).unwrap().0, name);
            let transform = *world.get::<Transform>(entity).unwrap();
            assert_eq!(transform.scale, scale);
            assert_eq!(transform.translation.y, scale.y * 0.5);
            let mesh = world.get::<MeshRef>(entity).unwrap();
            let material = world.get::<MaterialRef>(entity).unwrap();
            assert!(resources.mesh(mesh).is_some());
            assert!(resources.material(material).is_some());
            world.propagate_transforms().unwrap();
            assert_eq!(
                world.get::<GlobalTransform>(entity).unwrap().0,
                transform.to_matrix()
            );
        }
        assert_eq!(world.query::<&StudioName>().count(), 8);
    }

    #[test]
    fn studio_allocates_a_fresh_local_id_after_entity_slot_reuse() {
        let (mut world, _, _) = Mode::Editor.setup().unwrap();
        let mut props = StudioProps::new(&mut world).unwrap();
        let first = StudioProps::objects(&world);
        assert_eq!(first.len(), 4);
        assert_eq!(world.get::<StudioId>(first[0].0).unwrap().0, 1);

        let removed = first[1].0;
        assert!(world.despawn(removed));
        let (replacement, _) = props.add(&mut world, StudioProp::Cube).unwrap();
        assert_eq!(replacement.index(), removed.index());
        assert_ne!(replacement.generation(), removed.generation());
        assert_eq!(world.get::<StudioId>(replacement).unwrap().0, 5);
        assert_eq!(StudioProps::objects(&world).last().unwrap().0, replacement);
    }

    #[test]
    fn studio_lighting_presets_share_a_camera_and_have_the_expected_elevation() {
        let (world, _, a) = Mode::Studio(Daylight::Low).setup().unwrap();
        let (_, _, b) = Mode::Studio(Daylight::Side).setup().unwrap();
        assert_eq!(a, b);
        assert_eq!(world.query::<&Transform>().count(), 4);
        for (_, transform) in world.query::<&Transform>() {
            assert!((transform.translation.y - transform.scale.y * 0.5).abs() < 1e-6);
        }
        assert_eq!(world.query::<&Sweep>().count(), 0);
        for (light, elevation) in [(Daylight::Low, 8.5), (Daylight::Side, 35.0)] {
            let direction = light.direction();
            assert!((direction.length() - 1.0).abs() < 1e-6);
            assert!((direction.y.asin().to_degrees() - elevation).abs() < 1e-4);
        }
        let forward = (STUDIO_TARGET - STUDIO_EYE).with_y(0.0).normalize();
        assert!(Daylight::Low.direction().dot(forward) > 0.0);
        assert!(Daylight::Side.direction().dot(forward) < 0.0);
        let low_in_view = a.view().transform_vector3(Daylight::Low.direction());
        let tan_half_fov = 30.0_f32.to_radians().tan();
        let ndc = low_in_view.truncate() / (-low_in_view.z * tan_half_fov);
        assert!(ndc.y > 0.0 && ndc.y < 0.93);
        assert!(ndc.x.abs() < 1.6);
    }

    #[test]
    fn walking_stays_level_at_steep_pitch_and_shift_doubles_speed() {
        let start = camera().unwrap();
        let (mut normal, mut sprint) = (start, start);
        let look = Vec2::new(0.7, 1.3);
        walk(&mut normal, Vec2::ONE, look, 0.1, false);
        walk(&mut sprint, Vec2::ONE, look, 0.1, true);
        let displacement = normal.position() - start.position();
        assert!((displacement.length() - 0.3).abs() < 1.0e-6);
        assert!(displacement.y.abs() < 1.0e-6);
        assert!((sprint.position() - start.position()).abs_diff_eq(displacement * 2.0, 1.0e-6));
        assert!((normal.orientation() * Vec3::NEG_Z).y > 0.9);
    }

    #[test]
    fn only_four_props_move_and_global_transforms_follow() {
        let (mut world, _) = build().unwrap();
        let mut schedule = motion(&mut world);
        let before: Vec<_> = world
            .query::<&GlobalTransform>()
            .map(|(entity, transform)| (entity, *transform))
            .collect();
        advance(&mut world, &mut schedule, 0.1).unwrap();
        let mut changed = 0;
        for (entity, old) in before {
            let local = world.get::<Transform>(entity).unwrap();
            let new = world.get::<GlobalTransform>(entity).unwrap();
            assert_eq!(new.0, local.to_matrix());
            if old.0 != new.0 {
                assert!(world.get::<Sweep>(entity).is_some());
                changed += 1;
            }
        }
        assert_eq!(changed, 4);
    }

    #[test]
    fn courtyard_fixtures_are_grounded() {
        let (world, _) = build().unwrap();
        let transforms = world.query::<&Transform>();
        assert_eq!(transforms.count(), 35);
        for (_, transform) in world.query::<&Transform>() {
            assert!((transform.translation.y - transform.scale.y * 0.5).abs() < 1.0e-6);
            assert!(transform.scale.min_element() >= 0.45);
        }
    }
}
