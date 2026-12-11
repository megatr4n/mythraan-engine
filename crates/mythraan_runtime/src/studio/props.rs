use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

use mythraan_assets::{
    GlbMetadataError, import_glb_asset, import_pbr_gltf_asset, load_gltf_metadata,
    load_static_pbr_model_gltf, locate_model_assets,
};
use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use mythraan_ecs::{Entity, World};
use mythraan_math::{glam::Vec3, transform::Transform};
use mythraan_render::{
    GpuError,
    scene::{MaterialRef, Mesh, MeshRef, ModelUploadError, PbrModelPart},
};

use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioProp,
    studio_edit::{
        ImportedStudioMesh, ModelAsset, StudioId, StudioName, spawn_imported_prop,
        spawn_textured_model,
    },
    studio_scene::ImportedMeshes,
    studio_target::identify_scene,
};

use super::{
    glb_preview::{pack_for_studio, pack_textured_model},
    scene::block,
};

mod document;
#[cfg(test)]
mod tests;

pub(super) struct StudioProps {
    mesh: MeshRef,
    material: MaterialRef,
    next: [u64; 3],
    placed: u64,
    next_id: u64,
    imported: ImportedMeshes,
    textured: BTreeMap<AssetId, Arc<ModelAsset>>,
    textured_project: Option<Arc<DirVfs>>,
    textured_placements: u64,
}

impl StudioProps {
    pub(super) fn textured_mount(&self) -> Option<&DirVfs> {
        self.textured_project.as_deref()
    }

    pub(super) fn has_textured_assets(&self) -> bool {
        !self.textured.is_empty()
    }

    pub(super) fn inherit_mount(&mut self, previous: &Self, mount: &DirVfs) {
        self.textured_project = previous
            .textured_project
            .as_ref()
            .filter(|cached| std::ptr::eq(cached.as_ref(), mount))
            .cloned();
    }

    pub(super) fn remember_model(
        &mut self,
        id: AssetId,
        bounds: mythraan_math::aabb::Aabb,
        parts: Vec<(MeshRef, MaterialRef)>,
    ) -> Arc<ModelAsset> {
        let asset = Arc::new(ModelAsset { id, bounds, parts });
        self.textured.insert(asset.id, Arc::clone(&asset));
        asset
    }

    pub(super) fn new(world: &mut World) -> Result<Self, Box<dyn Error>> {
        let (mesh, material) = world
            .query::<(&MeshRef, &MaterialRef)>()
            .find(|(entity, _)| world.get::<crate::StudioSphere>(*entity).is_none())
            .map(|(_, (mesh, material))| (mesh.clone(), material.clone()))
            .ok_or_else(|| io::Error::other("missing studio prop template"))?;
        let mut entities: Vec<_> = world
            .query::<&StudioName>()
            .map(|(entity, _)| entity)
            .collect();
        entities.sort_unstable_by_key(|entity| entity.index());
        let next_id = entities.len() as u64 + 1;
        for (offset, entity) in entities.into_iter().enumerate() {
            let local = offset as u64 + 1;
            world.insert(
                entity,
                StudioId {
                    local,
                    order: local,
                },
            )?;
        }
        identify_scene(world);
        Ok(Self {
            mesh,
            material,
            next: [1; 3],
            placed: 0,
            next_id,
            imported: ImportedMeshes::new(),
            textured: BTreeMap::new(),
            textured_project: None,
            textured_placements: 0,
        })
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
        // The next unused ID exceeds the number of objects in any loaded document.
        let id = StudioId {
            local: self.next_id,
            order: self.next_id,
        };
        if let Err(error) = world
            .insert(entity, StudioName(name.clone()))
            .and_then(|_| world.insert(entity, id))
        {
            world.despawn(entity);
            return Err(error.into());
        }
        *suffix = next;
        self.placed = placed;
        self.next_id = next_id;
        Ok((entity, name))
    }

    pub(super) fn import_glb(
        &mut self,
        world: &mut World,
        mount: &DirVfs,
        path: &str,
        upload: impl FnOnce(Mesh) -> Result<MeshRef, GpuError>,
    ) -> Result<Entity, Box<dyn Error>> {
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("studio object identifiers exhausted"))?;
        let name = Path::new(path)
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::other("expected a relative GLB filename"))?;
        let asset = import_glb_asset(mount, path, fresh_asset_id()?)?;
        let id = asset.metadata.asset_id();
        verify_model_identity(mount, path, id)?;
        let (reference, bounds) = if let Some(cached) = self.imported.get(&id) {
            cached.clone()
        } else {
            let mesh = pack_for_studio(&asset.model)?;
            let bounds = mesh.bounds;
            let reference = upload(mesh)?;
            self.imported.insert(id, (reference.clone(), bounds));
            (reference, bounds)
        };
        let entity = spawn_imported_prop(
            world,
            format!("{name} {}", self.next_id),
            self.next_id,
            reference,
            self.material.clone(),
            ImportedStudioMesh { id, bounds },
        )
        .ok_or_else(|| io::Error::other("could not place the imported GLB"))?;
        self.next_id = next_id;
        Ok(entity)
    }

    pub(super) fn import_textured(
        &mut self,
        world: &mut World,
        mount: &Arc<DirVfs>,
        path: &str,
        upload: impl FnOnce(Vec<PbrModelPart>) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError>,
    ) -> Result<Entity, Box<dyn Error>> {
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("studio object identifiers exhausted"))?;
        let name = Path::new(path)
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::other("expected a relative glTF filename"))?;
        if self
            .textured_project
            .as_ref()
            .is_some_and(|active| !Arc::ptr_eq(active, mount))
        {
            return Err(
                io::Error::other("textured imports use one directory mount per scene").into(),
            );
        }
        let (id, decoded) = match load_gltf_metadata(mount, path) {
            Ok(metadata) => (metadata.asset_id(), None),
            Err(GlbMetadataError::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                let (model, metadata) = import_pbr_gltf_asset(mount, path, fresh_asset_id()?)?;
                (metadata.asset_id(), Some(model))
            }
            Err(error) => return Err(error.into()),
        };
        verify_model_identity(mount, path, id)?;
        let asset = if let Some(asset) = self.textured.get(&id) {
            Arc::clone(asset)
        } else {
            let model = match decoded {
                Some(model) => model,
                None => load_static_pbr_model_gltf(mount, path)?,
            };
            let (bounds, packed) = pack_textured_model(model)?;
            let parts = upload(packed).map_err(|(stage, error)| {
                io::Error::other(format!("{path} at {stage:?}: {error}"))
            })?;
            self.remember_model(id, bounds, parts)
        };
        self.textured_project = Some(Arc::clone(mount));
        let placement = self.textured_placements;
        let transform = Transform {
            translation: Vec3::new(
                (placement % 4) as f32 * 3.25,
                0.0,
                (placement / 4) as f32 * 3.25,
            ),
            ..Transform::IDENTITY
        };
        let entity = spawn_textured_model(
            world,
            format!("{name} {}", self.next_id),
            StudioId {
                local: self.next_id,
                order: self.next_id,
            },
            asset,
            transform,
        )
        .ok_or_else(|| io::Error::other("could not place the textured model"))?;
        self.next_id = next_id;
        self.textured_placements += 1;
        Ok(entity)
    }
}

fn fresh_asset_id() -> io::Result<AssetId> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let id = AssetId::from_random_bytes(bytes);
    check_model_id(id)?;
    Ok(id)
}

fn check_model_id(id: AssetId) -> io::Result<()> {
    if [STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID].contains(&id) {
        return Err(io::Error::other(format!(
            "model metadata uses reserved Studio asset ID {id}"
        )));
    }
    Ok(())
}

fn verify_model_identity(mount: &DirVfs, path: &str, id: AssetId) -> Result<(), Box<dyn Error>> {
    check_model_id(id)?;
    if locate_model_assets(mount, &BTreeSet::from([id]))?
        .get(&id)
        .map(String::as_str)
        != Some(path)
    {
        return Err(io::Error::other(format!(
            "model identity {id} changed while importing '{path}'"
        ))
        .into());
    }
    Ok(())
}
