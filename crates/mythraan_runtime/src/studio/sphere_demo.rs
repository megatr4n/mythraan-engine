use std::{error::Error, io};

use mythraan_ecs::World;
use mythraan_math::{
    camera::Camera,
    glam::{Quat, Vec3},
    transform::Transform,
};
use mythraan_render::scene::{Material, SceneResources};
use mythraan_scene::ScenePhysicsRole::{Dynamic, Static};

use crate::{StudioSphere, studio_edit::StudioName, studio_scene::studio_catalog};

pub(super) struct SphereDemo;

pub(super) fn setup() -> Result<(World, SceneResources, Camera), Box<dyn Error>> {
    let (mut resources, assets) = studio_catalog([169, 177, 186]);
    let teal = resources.insert_material(Material {
        base: [0.08, 0.37, 0.37, 1.0],
    });
    let ramp = Transform {
        translation: Vec3::Y * 0.60,
        rotation: Quat::from_rotation_z(-20.0_f32.to_radians()),
        scale: Vec3::new(3.0, 0.16, 1.5),
    };
    let ball_start = Transform {
        translation: ramp.translation + ramp.rotation * Vec3::new(-1.0, 0.59, 0.0),
        ..Transform::IDENTITY
    };
    let target = Transform {
        translation: Vec3::new(2.8, 0.375, 0.0),
        scale: Vec3::splat(0.75),
        ..Transform::IDENTITY
    };
    let mut world = World::new();
    for (name, pose, mesh, material, role) in [
        (
            "Ramp",
            ramp,
            assets.cube.clone(),
            assets.material.clone(),
            Static,
        ),
        ("Ball", ball_start, assets.sphere.clone(), teal, Dynamic),
        (
            "Target Cube",
            target,
            assets.cube.clone(),
            assets.material.clone(),
            Dynamic,
        ),
    ] {
        let entity = world.spawn()?;
        world.insert(entity, pose)?;
        world.insert(entity, mesh)?;
        world.insert(entity, material)?;
        world.insert(entity, role)?;
        world.insert(entity, StudioName(name.into()))?;
        if name == "Ball" {
            world.insert(entity, StudioSphere)?;
        }
    }
    world.resources_mut().insert(assets);
    world.resources_mut().insert(SphereDemo);
    world.propagate_transforms()?;
    let camera = Camera::looking_at(Vec3::new(4.6, 3.0, 6.0), Vec3::new(0.9, 0.55, 0.0), 3.0)
        .ok_or_else(|| io::Error::other("invalid sphere demo camera"))?;
    Ok((world, resources, camera))
}
