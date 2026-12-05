use std::{error::Error, io};

use mythraan_ecs::{Entity, World};
use mythraan_math::glam::Vec3;
use mythraan_render::scene::{MaterialRef, MeshRef};

use crate::{
    StudioProp,
    studio_edit::{StudioId, StudioName},
    studio_target::identify_scene,
};

use super::scene::block;

mod document;

pub(super) struct StudioProps {
    mesh: MeshRef,
    material: MaterialRef,
    next: [u64; 3],
    placed: u64,
    next_id: u64,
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
        })
    }

    pub(super) fn objects(world: &World) -> Vec<(Entity, String)> {
        Self::ordered(world)
            .into_iter()
            .filter_map(|(entity, _)| {
                let name = world.get::<StudioName>(entity)?;
                Some((entity, name.0.clone()))
            })
            .collect()
    }

    fn ordered(world: &World) -> Vec<(Entity, StudioId)> {
        let mut objects: Vec<_> = world
            .query::<&StudioId>()
            .map(|(entity, id)| (entity, *id))
            .collect();
        objects.sort_unstable_by_key(|(_, id)| id.order);
        objects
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
}
