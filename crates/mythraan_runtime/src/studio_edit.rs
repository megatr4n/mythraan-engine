use std::sync::Arc;

use mythraan_core::asset_id::AssetId;
use mythraan_ecs::{CommandBuffer, Entity, World};
use mythraan_math::{aabb::Aabb, transform::Transform};
use mythraan_render::scene::{MaterialRef, MeshRef};
use mythraan_scene::{
    LocalTransformRecord, ScenePhysicsMass, ScenePhysicsRole, ScenePhysicsSurface,
};

use mythraan_physics::PreviewGeometry;

use crate::{
    StudioCapsule, StudioSphere, StudioTarget, studio_scene::StudioAssets,
    studio_simulation::authored_shape,
};

/// Label of a prop in the example studio.
pub(crate) struct StudioName(pub(crate) String);

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ImportedStudioMesh {
    pub(crate) id: AssetId,
    pub(crate) bounds: Aabb,
}

/// Returns the local bounds of an imported studio prop.
#[must_use]
pub fn studio_imported_bounds(world: &World, entity: Entity) -> Option<Aabb> {
    world
        .get::<ImportedStudioMesh>(entity)
        .map(|mesh| mesh.bounds)
        .or_else(|| {
            world
                .get::<StudioModel>(entity)
                .map(|model| model.asset.bounds)
        })
}

/// Stable identifier within one authored studio scene.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct StudioId {
    pub(crate) local: u64,
    pub(crate) order: u64,
}

/// Collects the live studio objects in authored outliner order.
#[must_use]
pub fn studio_outliner(world: &World) -> Vec<(Entity, String)> {
    ordered_props(world)
        .into_iter()
        .filter_map(|(entity, _)| Some((entity, world.get::<StudioName>(entity)?.0.clone())))
        .collect()
}

pub(crate) fn ordered_props(world: &World) -> Vec<(Entity, StudioId)> {
    let mut objects: Vec<_> = world
        .query::<&StudioId>()
        .map(|(entity, id)| (entity, *id))
        .collect();
    objects.sort_unstable_by_key(|(_, id)| id.order);
    objects
}

/// A reversible deletion of one flat, named studio prop.
///
/// Apply or revert at a frame boundary on the world that issued the entity.
/// Reverting restores the prop under a fresh entity generation.
pub struct DeleteStudioProp {
    live: Option<Entity>,
    prop: PropState,
}

struct PropState {
    name: String,
    id: Option<StudioId>,
    transform: Transform,
    role: Option<ScenePhysicsRole>,
    surface: Option<ScenePhysicsSurface>,
    mass: Option<ScenePhysicsMass>,
    shape: PreviewGeometry,
    geometry: PropGeometry,
}

enum PropGeometry {
    Single(MeshRef, MaterialRef, Option<ImportedStudioMesh>),
    Model(Arc<ModelAsset>),
}

pub(crate) struct ModelAsset {
    #[cfg(target_os = "macos")]
    pub(crate) id: AssetId,
    pub(crate) bounds: Aabb,
    pub(crate) parts: Vec<(MeshRef, MaterialRef)>,
}

pub(crate) struct StudioModel {
    asset: Arc<ModelAsset>,
    parts: Vec<Entity>,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn sync_model_parts(world: &mut World, updates: &mut Vec<(Entity, Transform)>) {
    updates.clear();
    for (_, (transform, model)) in world.query::<(&Transform, &StudioModel)>() {
        for &part in &model.parts {
            if world
                .get::<Transform>(part)
                .is_some_and(|current| current != transform)
            {
                updates.push((part, *transform));
            }
        }
    }
    for &(part, transform) in updates.iter() {
        if let Some(current) = world.get_mut::<Transform>(part) {
            *current = transform;
        }
    }
}

impl DeleteStudioProp {
    /// Captures a live studio prop with no hierarchy links.
    #[must_use]
    pub fn new(world: &World, entity: Entity) -> Option<Self> {
        Some(Self {
            live: Some(entity),
            prop: PropState::capture(world, entity)?,
        })
    }

    /// Deletes the captured entity generation after checking that it is still a flat prop.
    pub fn apply(&mut self, world: &mut World) -> bool {
        let Some(entity) = self.live else {
            return false;
        };
        if !self.prop.remove(world, entity) {
            return false;
        }
        self.live = None;
        true
    }

    /// Re-creates a deleted prop and returns the new live entity handle.
    pub fn revert(&mut self, world: &mut World) -> Option<Entity> {
        if self.live.is_some() {
            return None;
        }
        let entity = self.prop.spawn(world)?;
        self.live = Some(entity);
        Some(entity)
    }
}

impl PropState {
    fn authored_mesh(world: &World, entity: Entity) -> Option<&MeshRef> {
        if world.get::<StudioCapsule>(entity).is_some()
            && let Some(assets) = world.resources().get::<StudioAssets>()
        {
            return Some(&assets.capsule);
        }
        world.get::<MeshRef>(entity)
    }

    fn capture(world: &World, entity: Entity) -> Option<Self> {
        if world.parent(entity).is_some() || world.children(entity).is_some() {
            return None;
        }
        let geometry = if let Some(model) = world.get::<StudioModel>(entity) {
            PropGeometry::Model(Arc::clone(&model.asset))
        } else {
            PropGeometry::Single(
                Self::authored_mesh(world, entity)?.clone(),
                world.get::<MaterialRef>(entity)?.clone(),
                world.get::<ImportedStudioMesh>(entity).copied(),
            )
        };
        Some(Self {
            name: world.get::<StudioName>(entity)?.0.clone(),
            id: world.get::<StudioId>(entity).copied(),
            transform: *world.get::<Transform>(entity)?,
            role: world.get::<ScenePhysicsRole>(entity).copied(),
            surface: world.get::<ScenePhysicsSurface>(entity).copied(),
            mass: world.get::<ScenePhysicsMass>(entity).copied(),
            shape: authored_shape(world, entity),
            geometry,
        })
    }

    fn matches(&self, world: &World, entity: Entity) -> bool {
        world.get::<Transform>(entity) == Some(&self.transform)
            && world.get::<ScenePhysicsRole>(entity).copied() == self.role
            && world.get::<ScenePhysicsSurface>(entity).copied() == self.surface
            && world.get::<ScenePhysicsMass>(entity).copied() == self.mass
            && authored_shape(world, entity) == self.shape
            && world.get::<StudioName>(entity).map(|name| name.0.as_str())
                == Some(self.name.as_str())
            && world.parent(entity).is_none()
            && world.children(entity).is_none()
            && match &self.geometry {
                PropGeometry::Single(_, _, imported) => {
                    world.get::<ImportedStudioMesh>(entity).copied() == *imported
                        && world.get::<MeshRef>(entity).is_some()
                        && world.get::<MaterialRef>(entity).is_some()
                }
                PropGeometry::Model(asset) => {
                    world.get::<StudioModel>(entity).is_some_and(|model| {
                        Arc::ptr_eq(asset, &model.asset)
                            && model.parts.len() == asset.parts.len()
                            && model.parts.iter().all(|&part| world.is_alive(part))
                    })
                }
            }
    }

    fn remove(&mut self, world: &mut World, entity: Entity) -> bool {
        if !self.matches(world, entity) {
            return false;
        }
        let mut commands = CommandBuffer::new();
        if let Some(model) = world.get::<StudioModel>(entity) {
            for &part in &model.parts {
                commands.despawn(part);
            }
        } else if let (
            PropGeometry::Single(mesh, material, _),
            Some(live_mesh),
            Some(live_material),
        ) = (
            &mut self.geometry,
            Self::authored_mesh(world, entity),
            world.get::<MaterialRef>(entity),
        ) {
            *mesh = live_mesh.clone();
            *material = live_material.clone();
        }
        commands.despawn(entity);
        let report = commands.flush(world);
        report.failures().is_empty() && !world.is_alive(entity)
    }

    fn spawn(&self, world: &mut World) -> Option<Entity> {
        self.spawn_checked(world, |_| true)
    }

    fn spawn_checked(
        &self,
        world: &mut World,
        ready: impl FnOnce(&[Entity]) -> bool,
    ) -> Option<Entity> {
        let mut commands = CommandBuffer::new();
        let prop = commands.spawn();
        let mut pending = Vec::new();
        commands.insert(&prop, StudioName(self.name.clone()));
        if let Some(id) = self.id {
            commands.insert(&prop, id);
        }
        commands.insert(&prop, self.transform);
        match self.shape {
            PreviewGeometry::Sphere(_) => commands.insert(&prop, StudioSphere),
            PreviewGeometry::Capsule { .. } => commands.insert(&prop, StudioCapsule),
            _ => {}
        }
        if let Some(role) = self.role {
            commands.insert(&prop, role);
        }
        if let Some(surface) = self.surface {
            commands.insert(&prop, surface);
        }
        if let Some(mass) = self.mass {
            commands.insert(&prop, mass);
        }
        match &self.geometry {
            PropGeometry::Single(mesh, material, imported) => {
                commands.insert(&prop, mesh.clone());
                commands.insert(&prop, material.clone());
                if let Some(imported) = imported {
                    commands.insert(&prop, *imported);
                }
            }
            PropGeometry::Model(asset) => {
                for (mesh, material) in &asset.parts {
                    let part = commands.spawn();
                    commands.insert(&part, self.transform);
                    commands.insert(&part, mesh.clone());
                    commands.insert(&part, material.clone());
                    pending.push(part);
                }
            }
        }
        let report = commands.flush(world);
        let parts: Vec<_> = pending
            .iter()
            .filter_map(|part| report.resolve(part))
            .collect();
        let root = report.resolve(&prop);
        if report.failures().is_empty()
            && parts.len() == pending.len()
            && ready(&parts)
            && let Some(entity) = root
        {
            if let PropGeometry::Model(asset) = &self.geometry {
                if world
                    .insert(
                        entity,
                        StudioModel {
                            asset: Arc::clone(asset),
                            parts: parts.clone(),
                        },
                    )
                    .is_ok()
                {
                    return Some(entity);
                }
            } else {
                return Some(entity);
            }
        }
        for entity in parts.into_iter().chain(root) {
            world.despawn(entity);
        }
        None
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn textured_asset_id(world: &World, entity: Entity) -> Option<AssetId> {
    world.get::<StudioModel>(entity).map(|model| model.asset.id)
}

pub(crate) fn spawn_textured_model(
    world: &mut World,
    name: String,
    id: StudioId,
    asset: Arc<ModelAsset>,
    transform: Transform,
) -> Option<Entity> {
    PropState {
        name,
        id: Some(id),
        transform,
        role: None,
        surface: None,
        mass: None,
        shape: PreviewGeometry::Cuboid,
        geometry: PropGeometry::Model(asset),
    }
    .spawn(world)
}

#[cfg(target_os = "macos")]
pub(crate) fn spawn_imported_prop(
    world: &mut World,
    name: String,
    local: u64,
    mesh: MeshRef,
    material: MaterialRef,
    imported: ImportedStudioMesh,
) -> Option<Entity> {
    PropState {
        name,
        id: Some(StudioId {
            local,
            order: local,
        }),
        transform: Transform::IDENTITY,
        role: None,
        surface: None,
        mass: None,
        shape: PreviewGeometry::Cuboid,
        geometry: PropGeometry::Single(mesh, material, Some(imported)),
    }
    .spawn(world)
}

/// The authored state needed to remove or restore a prop through history.
///
/// The snapshot follows the stable ID within one scene and retains the name,
/// outliner order, transform, resource handles, and any imported asset ID.
pub struct StudioPropSnapshot {
    target: StudioTarget,
    prop: PropState,
}

impl StudioPropSnapshot {
    /// Returns the stable identity used to find a prop restored through history.
    #[must_use]
    pub const fn target(&self) -> &StudioTarget {
        &self.target
    }

    /// Captures a valid, flat prop from its current generation.
    #[must_use]
    pub fn capture(world: &World, entity: Entity) -> Option<Self> {
        let target = StudioTarget::capture(world, entity)?;
        let prop = PropState::capture(world, entity)?;
        Transform::try_from(LocalTransformRecord::from(prop.transform)).ok()?;
        Some(Self { target, prop })
    }

    /// Checks that the prop still has the captured authored state.
    #[must_use]
    pub fn is_present(&self, world: &World) -> bool {
        self.matching_entity(world).is_some()
    }

    /// Checks that the prop's identifier is unused in its original scene.
    #[must_use]
    pub fn is_absent(&self, world: &World) -> bool {
        self.target.is_vacant(world)
    }

    /// Removes the expected prop at a frame boundary.
    pub fn remove(&mut self, world: &mut World) -> bool {
        self.matching_entity(world)
            .is_some_and(|entity| self.prop.remove(world, entity))
    }

    /// Restores the prop at a frame boundary and returns its new ECS generation.
    pub fn restore(&self, world: &mut World) -> Option<Entity> {
        if !self.is_absent(world) {
            return None;
        }
        self.prop.spawn(world)
    }

    fn matching_entity(&self, world: &World) -> Option<Entity> {
        let entity = self.target.resolve(world)?;
        (self.prop.matches(world, entity) && world.get::<StudioId>(entity).copied() == self.prop.id)
            .then_some(entity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_resized_capsule_restores_its_default_mesh_after_slot_reuse() {
        use crate::{STUDIO_CAPSULE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioCapsuleSize};
        use mythraan_render::scene::Mesh;
        use mythraan_scene::{SceneDocument, SceneObject};

        let doc = SceneDocument::new(
            3,
            [1, 2]
                .map(|id| SceneObject {
                    id,
                    name: format!("Capsule {id}"),
                    transform: Transform::IDENTITY.into(),
                    mesh: STUDIO_CAPSULE_MESH_ID,
                    material: STUDIO_NEUTRAL_MATERIAL_ID,
                })
                .into(),
        )
        .unwrap();
        let (mut world, mut resources) = crate::studio_world_from_document(&doc).unwrap();
        let rows = studio_outliner(&world);
        let (first, second) = (rows[0].0, rows[1].0);
        let first_size = StudioCapsuleSize::new(0.25, 1.2).unwrap();
        let second_size = StudioCapsuleSize::new(0.45, 1.6).unwrap();
        let preview_mesh = resources.insert_mesh(Mesh::unit_cube());
        world.insert(first, first_size).unwrap();
        world.insert(first, preview_mesh).unwrap();
        world.insert(second, second_size).unwrap();
        assert_eq!(
            StudioCapsuleSize::for_entity(&world, first),
            Some(first_size)
        );
        assert_eq!(
            StudioCapsuleSize::for_entity(&world, second),
            Some(second_size)
        );

        let mut deletion = DeleteStudioProp::new(&world, first).unwrap();
        assert!(deletion.apply(&mut world));
        let reused = world.spawn().unwrap();
        assert_eq!(reused.index(), first.index());
        assert!(StudioCapsuleSize::for_entity(&world, reused).is_none());
        let restored = deletion.revert(&mut world).unwrap();
        assert_eq!(
            StudioCapsuleSize::for_entity(&world, restored),
            Some(StudioCapsuleSize::default())
        );
        let mesh = resources
            .mesh(world.get::<MeshRef>(restored).unwrap())
            .unwrap();
        assert_eq!(mesh.bounds.max.y, 0.75);
        assert_eq!(
            StudioCapsuleSize::for_entity(&world, second),
            Some(second_size)
        );
    }

    #[test]
    fn undo_delete_restores_capsule_identity_after_slot_reuse() {
        let (mut world, _) = crate::studio_world_from_document(
            &mythraan_scene::SceneDocument::new(
                2,
                vec![mythraan_scene::SceneObject {
                    id: 1,
                    name: "Capsule".into(),
                    transform: Transform::IDENTITY.into(),
                    mesh: crate::STUDIO_CUBE_MESH_ID,
                    material: crate::STUDIO_NEUTRAL_MATERIAL_ID,
                }],
            )
            .unwrap(),
        )
        .unwrap();
        let original = studio_outliner(&world)[0].0;
        world.insert(original, StudioCapsule).unwrap();
        let mut deletion = DeleteStudioProp::new(&world, original).unwrap();
        assert!(deletion.apply(&mut world));
        let unrelated = world.spawn().unwrap();
        let restored = deletion.revert(&mut world).unwrap();
        assert!(world.get::<StudioCapsule>(restored).is_some());
        assert!(world.get::<StudioCapsule>(unrelated).is_none());
    }
    use crate::studio_target::identify_scene;
    use mythraan_math::{glam::Vec3, transform::GlobalTransform};
    use mythraan_render::scene::{Material, Mesh, SceneResources};

    fn fixture() -> (World, Entity, SceneResources) {
        let mut scene = SceneResources::default();
        let mesh = scene.insert_mesh(Mesh::unit_cube());
        let material = scene.insert_material(Material {
            base: [0.4, 0.6, 0.9, 1.0],
        });
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, StudioName("Wall".to_owned())).unwrap();
        world
            .insert(
                entity,
                StudioId {
                    local: 17,
                    order: 2,
                },
            )
            .unwrap();
        world.insert(entity, mesh).unwrap();
        world.insert(entity, material).unwrap();
        world
            .insert(
                entity,
                Transform {
                    translation: Vec3::Y,
                    ..Transform::IDENTITY
                },
            )
            .unwrap();
        (world, entity, scene)
    }

    #[test]
    fn physics_role_is_restored_on_the_new_generation_after_deletion() {
        let (mut world, entity, _) = fixture();
        identify_scene(&mut world);
        world.insert(entity, ScenePhysicsRole::Lift).unwrap();
        let mut deletion = StudioPropSnapshot::capture(&world, entity).unwrap();
        assert!(deletion.remove(&mut world));
        let unrelated = world.spawn().unwrap();
        assert_eq!(unrelated.index(), entity.index());
        assert_eq!(world.get::<ScenePhysicsRole>(unrelated), None);
        let restored = deletion.restore(&mut world).unwrap();
        assert_ne!(restored, entity);
        assert_eq!(
            world.get::<ScenePhysicsRole>(restored),
            Some(&ScenePhysicsRole::Lift)
        );
        assert!(deletion.remove(&mut world));
        assert!(world.is_alive(unrelated));
    }

    #[test]
    fn physics_surface_is_restored_on_the_new_generation_after_deletion() {
        use mythraan_scene::ScenePhysicsSurface;

        let (mut world, entity, _) = fixture();
        identify_scene(&mut world);
        let surface = ScenePhysicsSurface::new(0.8, 0.6).unwrap();
        world.insert(entity, surface).unwrap();
        let mut deletion = StudioPropSnapshot::capture(&world, entity).unwrap();
        let target = deletion.target().clone();
        assert!(deletion.remove(&mut world));
        let unrelated = world.spawn().unwrap();
        assert_eq!(unrelated.index(), entity.index());
        assert_eq!(world.get::<ScenePhysicsSurface>(unrelated), None);
        let restored = deletion.restore(&mut world).unwrap();
        assert_ne!(restored, entity);
        assert_eq!(target.resolve(&world), Some(restored));
        assert_eq!(world.get::<ScenePhysicsSurface>(restored), Some(&surface));
        assert!(deletion.remove(&mut world));
        assert!(world.is_alive(unrelated));
    }

    #[test]
    fn undo_delete_keeps_the_sphere_shape_on_its_restored_entity() {
        let (mut world, entity, _) = fixture();
        identify_scene(&mut world);
        world.insert(entity, StudioSphere).unwrap();
        let mut deletion = StudioPropSnapshot::capture(&world, entity).unwrap();
        assert!(deletion.remove(&mut world));
        let replacement = world.spawn().unwrap();
        assert_eq!(replacement.index(), entity.index());
        let restored = deletion.restore(&mut world).unwrap();
        assert!(world.get::<StudioSphere>(restored).is_some());
        assert!(world.get::<StudioSphere>(replacement).is_none());
    }

    #[test]
    fn physics_mass_follows_delete_undo_to_the_new_generation() {
        let (mut world, entity, _) = fixture();
        identify_scene(&mut world);
        let mass = ScenePhysicsMass::new(2.0).unwrap();
        world.insert(entity, mass).unwrap();
        let mut deletion = StudioPropSnapshot::capture(&world, entity).unwrap();
        let target = deletion.target().clone();
        assert!(deletion.remove(&mut world));
        let unrelated = world.spawn().unwrap();
        assert_eq!(unrelated.index(), entity.index());
        let restored = deletion.restore(&mut world).unwrap();
        assert_ne!(restored, entity);
        assert_eq!(target.resolve(&world), Some(restored));
        assert_eq!(world.get::<ScenePhysicsMass>(restored), Some(&mass));
        assert!(deletion.remove(&mut world));
        assert!(world.is_alive(unrelated));
        assert!(world.get::<ScenePhysicsMass>(unrelated).is_none());
    }

    #[test]
    fn delete_revert_and_redo_retain_the_prop_and_refresh_its_generation() {
        let (mut world, entity, scene) = fixture();
        let mut edit = DeleteStudioProp::new(&world, entity).unwrap();
        assert!(edit.revert(&mut world).is_none());
        assert!(edit.apply(&mut world));
        assert!(!world.is_alive(entity));
        assert!(!edit.apply(&mut world));
        let restored = edit.revert(&mut world).unwrap();
        assert_eq!(restored.index(), entity.index());
        assert_ne!(restored.generation(), entity.generation());
        assert_eq!(world.get::<StudioName>(restored).unwrap().0, "Wall");
        let id = world.get::<StudioId>(restored).unwrap();
        assert_eq!((id.local, id.order), (17, 2));
        assert!(
            scene
                .mesh(world.get::<MeshRef>(restored).unwrap())
                .is_some()
        );
        assert_eq!(
            scene
                .material(world.get::<MaterialRef>(restored).unwrap())
                .unwrap()
                .base,
            [0.4, 0.6, 0.9, 1.0]
        );
        world.propagate_transforms().unwrap();
        assert_eq!(
            world
                .get::<GlobalTransform>(restored)
                .unwrap()
                .0
                .transform_point3(Vec3::ZERO),
            Vec3::Y
        );
        assert!(edit.apply(&mut world));
        assert!(!world.is_alive(restored));
    }

    #[test]
    fn stale_or_parented_target_cannot_delete_a_replacement_or_descendant() {
        let (mut world, entity, _) = fixture();
        let mut edit = DeleteStudioProp::new(&world, entity).unwrap();
        let child = world.spawn().unwrap();
        world.set_parent(child, Some(entity)).unwrap();
        assert!(DeleteStudioProp::new(&world, entity).is_none());
        assert!(!edit.apply(&mut world));
        assert!(world.is_alive(child));
        world.set_parent(child, None).unwrap();
        assert!(world.despawn(entity));
        let other = world.spawn().unwrap();
        assert_eq!(other.index(), entity.index());
        assert!(!edit.apply(&mut world));
        assert!(world.is_alive(other));
    }

    #[test]
    fn history_prop_snapshot_keeps_authored_state_and_rejects_conflicts() {
        let (mut world, original, resources) = fixture();
        identify_scene(&mut world);
        let mut snapshot = StudioPropSnapshot::capture(&world, original).unwrap();
        assert!(snapshot.is_present(&world));
        assert!(snapshot.restore(&mut world).is_none());
        assert!(snapshot.remove(&mut world));
        assert!(snapshot.is_absent(&world));

        let unrelated = world.spawn().unwrap();
        assert_eq!(unrelated.index(), original.index());
        let restored = snapshot.restore(&mut world).unwrap();
        assert_ne!(restored, original);
        assert!(world.is_alive(unrelated));
        assert_eq!(studio_outliner(&world), [(restored, "Wall".to_owned())]);
        assert!(snapshot.is_present(&world));
        assert_eq!(world.get::<StudioName>(restored).unwrap().0, "Wall");
        assert_eq!(world.get::<StudioId>(restored).unwrap().order, 2);
        assert!(
            resources
                .mesh(world.get::<MeshRef>(restored).unwrap())
                .is_some()
        );
        assert!(
            resources
                .material(world.get::<MaterialRef>(restored).unwrap())
                .is_some()
        );
        world.get_mut::<Transform>(restored).unwrap().translation = Vec3::X;
        assert!(!snapshot.remove(&mut world));
        assert_eq!(
            world.get::<Transform>(restored).unwrap().translation,
            Vec3::X
        );
        assert!(snapshot.restore(&mut world).is_none());
    }

    #[test]
    fn history_prop_snapshot_cannot_restore_into_another_scene() {
        let (mut world, entity, _) = fixture();
        identify_scene(&mut world);
        let mut snapshot = StudioPropSnapshot::capture(&world, entity).unwrap();
        let mut replacement = World::new();
        identify_scene(&mut replacement);
        assert!(snapshot.remove(&mut world));
        assert!(!snapshot.is_absent(&replacement));
        assert!(snapshot.restore(&mut replacement).is_none());
        assert_eq!(replacement.query::<&StudioId>().count(), 0);
    }

    #[test]
    fn history_prop_snapshot_retains_the_imported_asset_id() {
        let (mut world, entity, _) = fixture();
        identify_scene(&mut world);
        let asset = AssetId::from_bytes([8; 16]);
        let bounds = Aabb {
            min: Vec3::ZERO,
            max: Vec3::splat(2.0),
        };
        world
            .insert(entity, ImportedStudioMesh { id: asset, bounds })
            .unwrap();
        let mut snapshot = StudioPropSnapshot::capture(&world, entity).unwrap();
        assert!(snapshot.remove(&mut world));
        let restored = snapshot.restore(&mut world).unwrap();
        assert_eq!(world.get::<ImportedStudioMesh>(restored).unwrap().id, asset);
        assert_eq!(
            world.get::<ImportedStudioMesh>(restored).unwrap().bounds,
            bounds
        );
    }

    #[test]
    fn textured_placement_history_keeps_copies_independent() {
        let (mut world, template, _) = fixture();
        identify_scene(&mut world);
        let handles = (
            world.get::<MeshRef>(template).unwrap().clone(),
            world.get::<MaterialRef>(template).unwrap().clone(),
        );
        let bounds = Aabb {
            min: Vec3::ZERO,
            max: Vec3::splat(2.0),
        };
        let model = std::sync::Arc::new(ModelAsset {
            #[cfg(target_os = "macos")]
            id: AssetId::from_bytes([56; 16]),
            bounds,
            parts: vec![handles.clone(), handles],
        });
        let make = |local| PropState {
            name: format!("Model {local}"),
            id: Some(StudioId {
                local,
                order: local,
            }),
            transform: Transform::IDENTITY,
            role: None,
            surface: None,
            mass: None,
            shape: PreviewGeometry::Cuboid,
            geometry: PropGeometry::Model(model.clone()),
        };
        let a = make(18).spawn(&mut world).unwrap();
        let b = make(19).spawn(&mut world).unwrap();
        assert_eq!(studio_outliner(&world).len(), 3);
        assert_eq!(studio_imported_bounds(&world, a), Some(bounds));
        assert_eq!(world.query::<&MeshRef>().count(), 5);
        let moved = Transform {
            translation: Vec3::new(4.0, 2.0, -1.0),
            scale: Vec3::new(0.5, 2.0, 1.5),
            ..Transform::IDENTITY
        };
        *world.get_mut::<Transform>(a).unwrap() = moved;
        let mut updates = Vec::new();
        sync_model_parts(&mut world, &mut updates);
        assert_eq!(updates.len(), 2);
        sync_model_parts(&mut world, &mut updates);
        assert!(updates.is_empty());
        world.propagate_transforms().unwrap();
        let check_parts = |world: &World, root, expected| {
            let model = world.get::<StudioModel>(root).unwrap();
            for &part in &model.parts {
                assert_eq!(*world.get::<Transform>(part).unwrap(), expected);
                assert!(world.parent(part).is_none());
            }
        };
        check_parts(&world, a, moved);
        check_parts(&world, b, Transform::IDENTITY);
        let mut edit = StudioPropSnapshot::capture(&world, a).unwrap();
        for _ in 0..5 {
            assert!(edit.remove(&mut world));
            assert_eq!(world.query::<&MeshRef>().count(), 3);
            assert!(world.is_alive(b));
            let restored = edit.restore(&mut world).unwrap();
            assert_ne!(restored, a);
            assert_eq!(world.query::<&MeshRef>().count(), 5);
            check_parts(&world, restored, moved);
            check_parts(&world, b, Transform::IDENTITY);
        }
        let failed = make(20).spawn_checked(&mut world, |parts| {
            assert_eq!(parts.len(), 2);
            false
        });
        assert!(failed.is_none());
        assert_eq!(studio_outliner(&world).len(), 3);
        assert_eq!(world.query::<&MeshRef>().count(), 5);
    }
}
