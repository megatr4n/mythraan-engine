use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_render::scene::{MaterialRef, MeshRef};
use mythraan_scene::{SceneDocument, SceneObject, SceneValidationError};

use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioSceneError, StudioSceneRequest,
    StudioSceneResponse,
    studio_edit::{StudioId, StudioName},
    studio_target::identify_scene,
};

use super::StudioProps;

impl StudioProps {
    pub(in crate::studio) fn document_request(
        &mut self,
        world: &mut World,
        outliner: &mut Vec<(Entity, String)>,
        request: StudioSceneRequest,
    ) -> Result<StudioSceneResponse, StudioSceneError> {
        match request {
            StudioSceneRequest::Snapshot => self.snapshot(world).map(StudioSceneResponse::Snapshot),
            StudioSceneRequest::Replace(document) => {
                let candidate = self.build_world(&document)?;
                let objects = Self::objects(&candidate);
                let next_names = next_names(document.objects());
                *world = candidate;
                *outliner = objects;
                self.next_id = document.next_local_id();
                self.placed = document.objects().len() as u64;
                self.next = next_names;
                Ok(StudioSceneResponse::Replaced)
            }
        }
    }

    fn snapshot(&self, world: &World) -> Result<SceneDocument, StudioSceneError> {
        let ordered = Self::ordered(world);
        let mut objects = Vec::with_capacity(ordered.len());
        for (entity, StudioId { local: id, .. }) in ordered {
            if world.parent(entity).is_some() || world.children(entity).is_some() {
                return Err(StudioSceneError::Hierarchy(id));
            }
            let name =
                world
                    .get::<StudioName>(entity)
                    .ok_or(StudioSceneError::MissingComponent {
                        id,
                        component: "name",
                    })?;
            let transform =
                world
                    .get::<Transform>(entity)
                    .ok_or(StudioSceneError::MissingComponent {
                        id,
                        component: "transform",
                    })?;
            if world.get::<MeshRef>(entity).is_none() || world.get::<MaterialRef>(entity).is_none()
            {
                return Err(StudioSceneError::MissingComponent {
                    id,
                    component: "render assets",
                });
            }
            objects.push(SceneObject {
                id,
                name: name.0.clone(),
                transform: (*transform).into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            });
        }
        Ok(SceneDocument::new(self.next_id, objects)?)
    }

    fn build_world(&self, document: &SceneDocument) -> Result<World, StudioSceneError> {
        document.validate()?;
        for object in document.objects() {
            if object.mesh != STUDIO_CUBE_MESH_ID {
                return Err(StudioSceneError::UnknownMesh {
                    id: object.id,
                    asset: object.mesh,
                });
            }
            if object.material != STUDIO_NEUTRAL_MATERIAL_ID {
                return Err(StudioSceneError::UnknownMaterial {
                    id: object.id,
                    asset: object.material,
                });
            }
        }
        let mut world = World::new();
        for (order, object) in document.objects().iter().enumerate() {
            let transform = Transform::try_from(object.transform).map_err(|source| {
                SceneValidationError::InvalidTransform {
                    id: object.id,
                    source,
                }
            })?;
            let entity = world.spawn()?;
            world.insert(
                entity,
                StudioId {
                    local: object.id,
                    order: order as u64,
                },
            )?;
            world.insert(entity, StudioName(object.name.clone()))?;
            world.insert(entity, transform)?;
            world.insert(entity, self.mesh.clone())?;
            world.insert(entity, self.material.clone())?;
        }
        world.propagate_transforms()?;
        identify_scene(&mut world);
        Ok(world)
    }
}

fn next_names(objects: &[SceneObject]) -> [u64; 3] {
    ["Cube ", "Wall ", "Pillar "].map(|prefix| {
        objects
            .iter()
            .filter_map(|object| object.name.strip_prefix(prefix)?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    })
}

#[cfg(test)]
mod tests;
