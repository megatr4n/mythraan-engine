use std::{
    collections::BTreeMap,
    error::Error,
    fs::File,
    io::{self, Read},
    path::Path,
};

use mythraan_assets::import_glb_asset;
use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use mythraan_ecs::{Entity, World};
use mythraan_math::{aabb::Aabb, glam::Vec3};
use mythraan_render::{
    GpuError,
    scene::{MaterialRef, Mesh, MeshRef},
};

use crate::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioProp,
    studio_edit::{ImportedStudioMesh, StudioId, StudioName, spawn_imported_prop},
    studio_target::identify_scene,
};

use super::{glb_preview::pack_for_studio, scene::block};

mod document;
#[cfg(test)]
mod tests;

pub(super) struct StudioProps {
    mesh: MeshRef,
    material: MaterialRef,
    next: [u64; 3],
    placed: u64,
    next_id: u64,
    imported: BTreeMap<AssetId, (MeshRef, Aabb)>,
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
            imported: BTreeMap::new(),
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
        let mut bytes = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let asset = import_glb_asset(mount, path, AssetId::from_random_bytes(bytes))?;
        let id = asset.metadata.asset_id();
        if [STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID].contains(&id) {
            return Err(io::Error::other("GLB metadata uses a reserved studio asset ID").into());
        }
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
}
