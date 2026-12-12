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
    STUDIO_NEUTRAL_MATERIAL_ID, StudioCapsule, StudioProp,
    studio_edit::{
        ImportedStudioMesh, ModelAsset, StudioId, StudioName, spawn_imported_prop,
        spawn_textured_model,
    },
    studio_scene::{ImportedMeshes, RoundedProp, StudioAssets, is_studio_mesh},
    studio_target::identify_scene,
};

use super::{
    glb_preview::{pack_for_studio, pack_textured_model},
    scene::block,
};

use mythraan_scene::ScenePhysicsRole;

#[cfg(test)]
mod capsule_authoring_tests;
mod capsule_meshes;
mod document;
#[cfg(test)]
mod sphere_authoring_tests;
#[cfg(test)]
mod tests;

pub(super) struct StudioProps {
    assets: StudioAssets,
    next: [u64; 5],
    placed: u64,
    next_id: u64,
    imported: ImportedMeshes,
    textured: BTreeMap<AssetId, Arc<ModelAsset>>,
    textured_project: Option<Arc<DirVfs>>,
    textured_placements: u64,
    capsule_meshes: Vec<capsule_meshes::CapsuleMesh>,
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
        let assets = world
            .resources()
            .get::<StudioAssets>()
            .cloned()
            .ok_or_else(|| io::Error::other("missing studio prop catalog"))?;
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
            assets,
            next: [1; 5],
            placed: 0,
            next_id,
            imported: ImportedMeshes::new(),
            textured: BTreeMap::new(),
            textured_project: None,
            textured_placements: 0,
            capsule_meshes: Vec::new(),
        })
    }

    pub(super) fn add(
        &mut self,
        world: &mut World,
        prop: StudioProp,
    ) -> Result<(Entity, String), Box<dyn Error>> {
        let (label, kind, size) = match prop {
            StudioProp::Cube => ("Cube", 0, Vec3::ONE),
            StudioProp::Wall => ("Wall", 1, Vec3::new(1.8, 1.4, 0.3)),
            StudioProp::Pillar => ("Pillar", 2, Vec3::new(0.55, 2.1, 0.55)),
        };
        self.place(world, label, kind, size, None)
    }

    pub(super) fn add_sphere(
        &mut self,
        world: &mut World,
    ) -> Result<(Entity, String), Box<dyn Error>> {
        self.add_rounded(world, "Sphere", 3, RoundedProp::Sphere)
    }

    pub(super) fn add_capsule(
        &mut self,
        world: &mut World,
    ) -> Result<(Entity, String), Box<dyn Error>> {
        self.add_rounded(world, "Capsule", 4, RoundedProp::Capsule)
    }

    fn add_rounded(
        &mut self,
        world: &mut World,
        label: &str,
        kind: usize,
        prop: RoundedProp,
    ) -> Result<(Entity, String), Box<dyn Error>> {
        if world
            .resources()
            .get::<super::physics_demo::PhysicsDemo>()
            .is_some()
        {
            return Err(io::Error::other("the physics demo uses a fixed fixture").into());
        }
        self.place(world, label, kind, Vec3::ONE, Some(prop))
    }

    fn place(
        &mut self,
        world: &mut World,
        label: &str,
        kind: usize,
        size: Vec3,
        rounded: Option<RoundedProp>,
    ) -> Result<(Entity, String), Box<dyn Error>> {
        let suffix = self.next[kind];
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
        let lift = if matches!(rounded, Some(RoundedProp::Capsule)) {
            StudioCapsule::HALF_SEGMENT + StudioCapsule::RADIUS - 0.5
        } else {
            0.0
        };
        let base = Vec3::new(
            -3.3 + 2.2 * (self.placed % 4) as f32,
            lift,
            3.3 + 2.2 * (self.placed / 4) as f32,
        );
        let name = format!("{label} {suffix}");

        let mesh = rounded.map_or(&self.assets.cube, |prop| prop.mesh(&self.assets));
        let entity = block(world, mesh, &self.assets.material, base, size)?;
        // The next unused ID exceeds the number of objects in any loaded document.
        let id = StudioId {
            local: self.next_id,
            order: self.next_id,
        };
        let insert = (|| {
            world.insert(entity, StudioName(name.clone()))?;
            world.insert(entity, id)?;
            if let Some(prop) = rounded {
                prop.insert_marker(world, entity)?;
                world.insert(entity, ScenePhysicsRole::Dynamic)?;
            }
            Ok::<_, mythraan_ecs::WorldInsertError>(())
        })();
        if let Err(error) = insert {
            world.despawn(entity);
            return Err(error.into());
        }
        self.next[kind] = next;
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
            self.assets.material.clone(),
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
    if is_studio_mesh(id) || id == STUDIO_NEUTRAL_MATERIAL_ID {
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
