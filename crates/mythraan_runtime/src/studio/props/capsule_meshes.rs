use std::io;

use mythraan_render::{Renderer, scene::SceneRenderer};
use winit::window::Window;

use super::*;
use crate::{StudioCapsuleSize, StudioTarget, studio_sphere_mesh::capsule_mesh_for};

pub(super) struct CapsuleMesh {
    target: StudioTarget,
    entity: Entity,
    mesh: MeshRef,
}

impl StudioProps {
    pub(in crate::studio) async fn resize_capsule(
        &mut self,
        world: &mut World,
        entity: Entity,
        size: StudioCapsuleSize,
        renderer: &mut Renderer<Window>,
        scene: &mut SceneRenderer,
    ) -> Result<(), Box<dyn Error>> {
        let invalid = || io::Error::other("the capsule is no longer in the active scene");
        let current = StudioCapsuleSize::for_entity(world, entity).ok_or_else(invalid)?;
        let target = StudioTarget::capture(world, entity).ok_or_else(invalid)?;
        if world.get::<MeshRef>(entity).is_none()
            || world
                .resources()
                .get::<super::super::physics_demo::PhysicsDemo>()
                .is_some()
        {
            return Err(invalid().into());
        }
        if current == size {
            return Ok(());
        }
        let prior = world.insert(entity, size)?;
        let slot = self
            .capsule_meshes
            .iter()
            .position(|entry| entry.entity == entity && entry.target.belongs_to(world));
        let result = self
            .update_capsule_mesh(target, entity, size, slot, renderer, scene)
            .await;
        match result {
            Ok(mesh) => {
                *world.get_mut::<MeshRef>(entity).ok_or_else(invalid)? = mesh;
                if size == StudioCapsuleSize::default() {
                    world.remove::<StudioCapsuleSize>(entity);
                }
                Ok(())
            }
            Err(error) => {
                if let Some(prior) = prior {
                    world.insert(entity, prior)?;
                } else {
                    world.remove::<StudioCapsuleSize>(entity);
                }
                Err(error.into())
            }
        }
    }

    async fn update_capsule_mesh(
        &mut self,
        target: StudioTarget,
        entity: Entity,
        size: StudioCapsuleSize,
        slot: Option<usize>,
        renderer: &mut Renderer<Window>,
        scene: &mut SceneRenderer,
    ) -> Result<MeshRef, GpuError> {
        let custom = (size != StudioCapsuleSize::default()).then(|| capsule_mesh_for(size));
        match (custom, slot) {
            (Some(mesh), Some(index)) => {
                let reference = &self.capsule_meshes[index].mesh;
                renderer
                    .edit_scene_mesh(scene, reference, Some(mesh))
                    .await?;
                Ok(reference.clone())
            }
            (Some(mesh), None) => {
                let reference = renderer.register_scene_mesh(scene, mesh).await?;
                self.capsule_meshes.push(CapsuleMesh {
                    target,
                    entity,
                    mesh: reference.clone(),
                });
                Ok(reference)
            }
            (None, slot) => {
                if let Some(index) = slot {
                    renderer
                        .edit_scene_mesh(scene, &self.capsule_meshes[index].mesh, None)
                        .await?;
                    self.capsule_meshes.swap_remove(index);
                }
                Ok(self.assets.capsule.clone())
            }
        }
    }

    pub(in crate::studio) async fn retire_capsule_meshes(
        &mut self,
        world: &World,
        renderer: &mut Renderer<Window>,
        scene: &mut SceneRenderer,
    ) -> Result<(), GpuError> {
        for index in (0..self.capsule_meshes.len()).rev() {
            let entry = &self.capsule_meshes[index];
            if !entry.target.belongs_to(world) || !world.is_alive(entry.entity) {
                renderer.edit_scene_mesh(scene, &entry.mesh, None).await?;
                self.capsule_meshes.swap_remove(index);
            }
        }
        Ok(())
    }
}
