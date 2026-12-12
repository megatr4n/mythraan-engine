use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    io,
};

use mythraan_assets::{
    load_glb_metadata, load_gltf_metadata, load_static_model_glb, load_static_pbr_model_gltf,
    locate_model_assets,
};
use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use mythraan_ecs::{Entity, World};
use mythraan_math::{aabb::Aabb, transform::Transform};
use mythraan_render::scene::{MaterialRef, MeshRef, PbrModelPart, SceneResources};
use mythraan_scene::{
    SceneDocument, SceneObject, ScenePhysicsMass, ScenePhysicsRole, ScenePhysicsSurface,
};

use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, STUDIO_SPHERE_MESH_ID, StudioSceneError,
    StudioSceneRequest, StudioSceneResponse,
    studio_edit::{
        ImportedStudioMesh, StudioId, StudioName, ordered_props, studio_outliner, textured_asset_id,
    },
    studio_scene::{
        EDITOR_STUDIO_SRGB, ImportedMeshes, build_studio_world, build_studio_world_with_models,
        is_studio_mesh, studio_catalog, validate_sphere_settings,
    },
};

use super::StudioProps;
use crate::studio::glb_preview::{pack_for_studio, pack_textured_model};

pub(in crate::studio) struct ProjectCatalog {
    pub(in crate::studio) resources: SceneResources,
    pub(in crate::studio) props: StudioProps,
    pub(in crate::studio) models: Vec<PendingModel>,
}

pub(in crate::studio) struct PendingModel {
    pub(in crate::studio) id: AssetId,
    pub(in crate::studio) path: String,
    pub(in crate::studio) bounds: Aabb,
    pub(in crate::studio) parts: Vec<PbrModelPart>,
}

impl StudioProps {
    pub(in crate::studio) fn load_project_document(
        mount: &DirVfs,
        document: &SceneDocument,
    ) -> Result<ProjectCatalog, Box<dyn Error>> {
        document.validate()?;
        let wanted: BTreeSet<_> = document
            .objects()
            .iter()
            .map(|object| object.mesh)
            .filter(|&id| !is_studio_mesh(id) && id != STUDIO_NEUTRAL_MATERIAL_ID)
            .collect();
        let mut imported = ImportedMeshes::new();
        let (mut resources, assets) = studio_catalog(EDITOR_STUDIO_SRGB);
        let mut models = Vec::new();
        for (id, path) in locate_model_assets(mount, &wanted)? {
            if std::path::Path::new(&path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("gltf"))
            {
                let (bounds, parts) = load_static_pbr_model_gltf(mount, &path)
                    .map_err(|error| io::Error::other(format!("model {id} '{path}': {error}")))
                    .and_then(|model| {
                        pack_textured_model(model).map_err(|error| {
                            io::Error::other(format!("model {id} '{path}': {error}"))
                        })
                    })?;
                if load_gltf_metadata(mount, &path)?.asset_id() != id {
                    return Err(io::Error::other(format!(
                        "asset identity {id} for '{path}' changed while opening the scene"
                    ))
                    .into());
                }
                models.push(PendingModel {
                    id,
                    path,
                    bounds,
                    parts,
                });
                continue;
            }
            let model = load_static_model_glb(mount, &path)?;
            if load_glb_metadata(mount, &path)?.asset_id() != id {
                return Err(io::Error::other(format!(
                    "asset metadata for '{path}' changed while opening the scene"
                ))
                .into());
            }
            let packed = pack_for_studio(&model)
                .map_err(|error| io::Error::new(error.kind(), format!("{path}: {error}")))?;
            let bounds = packed.bounds;
            imported.insert(id, (resources.insert_mesh(packed), bounds));
        }
        let props = Self {
            assets,
            imported,
            textured: BTreeMap::new(),
            textured_project: None,
            textured_placements: 0,
            next: next_names(document.objects()),
            placed: document.objects().len() as u64,
            next_id: document.next_local_id(),
        };
        Ok(ProjectCatalog {
            resources,
            props,
            models,
        })
    }

    pub(in crate::studio) fn restore_document(
        &mut self,
        document: &SceneDocument,
    ) -> Result<World, StudioSceneError> {
        let world =
            build_studio_world_with_models(document, &self.assets, &self.imported, &self.textured)?;
        self.textured_placements = document
            .objects()
            .iter()
            .filter(|object| self.textured.contains_key(&object.mesh))
            .count() as u64;
        Ok(world)
    }

    pub(in crate::studio) fn document_request(
        &mut self,
        world: &mut World,
        outliner: &mut Vec<(Entity, String)>,
        request: StudioSceneRequest,
    ) -> Result<StudioSceneResponse, StudioSceneError> {
        match request {
            StudioSceneRequest::Snapshot => self.snapshot(world).map(StudioSceneResponse::Snapshot),
            StudioSceneRequest::Replace(document) => {
                let candidate =
                    build_studio_world(&document, &self.assets, &ImportedMeshes::new())?;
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
        let mut roles = Vec::new();
        let mut surfaces = Vec::new();
        let mut masses = Vec::new();
        for (entity, StudioId { local: id, .. }) in ordered {
            let sphere = world.get::<crate::StudioSphere>(entity).is_some();
            if world.get::<crate::StudioCapsule>(entity).is_some()
                || (sphere
                    && world
                        .resources()
                        .get::<super::super::physics_demo::PhysicsDemo>()
                        .is_some())
            {
                return Err(StudioSceneError::MissingComponent {
                    id,
                    component: "persistable mesh asset",
                });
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
            let role = world.get::<ScenePhysicsRole>(entity).copied();
            let mass = world.get::<ScenePhysicsMass>(entity).copied();
            if sphere {
                validate_sphere_settings(id, transform.scale, role, mass.is_some())?;
            }
            let mesh = if let Some(asset) = textured_asset_id(world, entity) {
                asset
            } else {
                if world.get::<MeshRef>(entity).is_none()
                    || world.get::<MaterialRef>(entity).is_none()
                {
                    return Err(StudioSceneError::MissingComponent {
                        id,
                        component: "render assets",
                    });
                }
                if sphere {
                    STUDIO_SPHERE_MESH_ID
                } else {
                    world
                        .get::<ImportedStudioMesh>(entity)
                        .map_or(STUDIO_CUBE_MESH_ID, |mesh| mesh.id)
                }
            };
            objects.push(SceneObject {
                id,
                name: name.0.clone(),
                transform: (*transform).into(),
                mesh,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            });
            if let Some(role) = role {
                roles.push((id, role));
            }
            if let Some(&surface) = world.get::<ScenePhysicsSurface>(entity) {
                surfaces.push((id, surface));
            }
            if let Some(mass) = mass {
                masses.push((id, mass));
            }
        }
        Ok(SceneDocument::new(self.next_id, objects)?
            .with_physics_roles(roles)?
            .with_physics_surfaces(surfaces)?
            .with_physics_masses(masses)?)
    }
}

fn next_names(objects: &[SceneObject]) -> [u64; 4] {
    ["Cube ", "Wall ", "Pillar ", "Sphere "].map(|prefix| {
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
