use std::{error::Error, io};

use mythraan_ecs::{Entity, QueryMut, Res, Schedule, SystemAccess, World};
use mythraan_math::{camera::Camera, glam::Vec3, transform::Transform};
use mythraan_render::scene::{Material, MaterialRef, Mesh, MeshRef, SceneResources};

pub(super) fn camera() -> Result<Camera, io::Error> {
    Camera::looking_at(Vec3::new(0.0, 1.65, 8.0), Vec3::new(0.0, 1.25, 0.0), 3.0)
        .ok_or_else(|| io::Error::other("invalid walkthrough camera"))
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
    block(
        &mut world,
        &cube,
        &stone,
        Vec3::new(0.0, -0.30, 0.0),
        Vec3::new(40.0, 0.30, 40.0),
    )?;
    block(
        &mut world,
        &cube,
        &terracotta,
        Vec3::new(1.3, 0.0, 4.0),
        Vec3::new(0.45, 0.45, 0.45),
    )?;
    for side in [-1.0, 1.0] {
        for (z, height) in [(4.5, 2.1), (0.5, 2.7), (-3.5, 2.4), (-7.5, 3.1)] {
            block(
                &mut world,
                &cube,
                &sand,
                Vec3::new(side * 3.2, 0.0, z),
                Vec3::new(0.55, height, 0.60),
            )?;
        }
        for z in [-5.6, 0.5] {
            block(
                &mut world,
                &cube,
                &stone,
                Vec3::new(side * 6.6, 0.0, z),
                Vec3::new(0.48, 2.2, 3.2),
            )?;
        }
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
    for (x, height) in [(-4.5, 2.3), (0.0, 1.6), (4.5, 2.8)] {
        block(
            &mut world,
            &cube,
            &sand,
            Vec3::new(x, 0.0, -9.5),
            Vec3::new(3.2, height, 0.58),
        )?;
    }
    for (x, z) in [
        (-4.8, 3.0),
        (4.6, 2.2),
        (-2.0, -1.8),
        (4.8, -4.0),
        (-4.7, -6.5),
    ] {
        for (offset, size, paint) in [
            (Vec3::ZERO, Vec3::new(1.15, 0.95, 0.80), &teal),
            (
                Vec3::new(0.85, 0.0, 0.59),
                Vec3::new(0.48, 0.66, 0.52),
                &sand,
            ),
            (
                Vec3::new(-0.60, 0.0, 0.85),
                Vec3::new(0.46, 0.49, 0.45),
                &terracotta,
            ),
        ] {
            block(
                &mut world,
                &cube,
                paint,
                Vec3::new(x, 0.0, z) + offset,
                size,
            )?;
        }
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
    Ok(entity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::transform::GlobalTransform;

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
        assert!(transforms.count() >= 32);
        for (_, transform) in world.query::<&Transform>() {
            if transform.scale.x == 40.0 {
                assert!((transform.translation.y + transform.scale.y * 0.5).abs() < 1.0e-6);
            } else {
                assert!((transform.translation.y - transform.scale.y * 0.5).abs() < 1.0e-6);
                assert!(transform.scale.min_element() >= 0.45);
            }
        }
    }
}
