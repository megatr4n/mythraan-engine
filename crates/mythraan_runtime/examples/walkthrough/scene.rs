use std::{error::Error, io};

use mythraan_ecs::{Entity, World};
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
    world.propagate_transforms()?;
    Ok((world, resources))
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
