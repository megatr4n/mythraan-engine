use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_render::scene::{MaterialRef, MeshRef};
use mythraan_scene::{SceneDocument, SceneObject};

use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioSceneError, StudioSceneRequest,
    StudioSceneResponse,
    studio_edit::{ImportedStudioMesh, StudioId, StudioName, ordered_props, studio_outliner},
    studio_scene::{ImportedMeshes, build_studio_world},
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
                let candidate = build_studio_world(
                    &document,
                    &self.mesh,
                    &self.material,
                    &ImportedMeshes::new(),
                )?;
                let objects = studio_outliner(&candidate);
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
        let ordered = ordered_props(world);
        let mut objects = Vec::with_capacity(ordered.len());
        for (entity, StudioId { local: id, .. }) in ordered {
            if let Some(mesh) = world.get::<ImportedStudioMesh>(entity) {
                return Err(StudioSceneError::UnknownMesh { id, asset: mesh.id });
            }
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
