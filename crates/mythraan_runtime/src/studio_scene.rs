use std::{collections::BTreeMap, sync::Arc};

use mythraan_core::asset_id::AssetId;
use mythraan_ecs::{EntityAllocError, World, WorldInsertError};
use mythraan_math::{aabb::Aabb, color::Color, glam::Vec3, transform::Transform};
use mythraan_render::scene::{Material, MaterialRef, Mesh, MeshRef, SceneResources};
use mythraan_scene::{SceneDocument, ScenePhysicsRole, SceneValidationError};
use thiserror::Error;

use crate::{
    StudioCapsule, StudioSphere,
    studio_edit::{ImportedStudioMesh, ModelAsset, StudioId, StudioName, spawn_textured_model},
    studio_target::identify_scene,
};

#[cfg(test)]
mod capsule_tests;
#[cfg(test)]
mod sphere_tests;

/// Asset identifier for the built-in studio cube, including its scaled prop templates.
pub const STUDIO_CUBE_MESH_ID: AssetId = AssetId::from_bytes([
    0xb5, 0x05, 0x10, 0xd1, 0x63, 0x11, 0x4d, 0x63, 0xb9, 0xe4, 0x06, 0x08, 0xca, 0x7e, 0x91, 0xf3,
]);

/// Asset identifier for the built-in sphere mesh and its fixed-radius collider.
pub const STUDIO_SPHERE_MESH_ID: AssetId = AssetId::from_bytes([
    0x76, 0xd4, 0x8b, 0x84, 0x3a, 0xb8, 0x49, 0xd9, 0x98, 0x19, 0x49, 0x35, 0x6e, 0x82, 0xe1, 0xaf,
]);

/// Asset identifier for the built-in capsule mesh at its authored dimensions.
pub const STUDIO_CAPSULE_MESH_ID: AssetId = AssetId::from_bytes([
    0x1b, 0x74, 0x08, 0x28, 0xf7, 0x47, 0x4f, 0x08, 0xbf, 0x69, 0x13, 0xe4, 0x88, 0x4f, 0x51, 0x43,
]);

/// Asset identifier for the built-in studio neutral material.
pub const STUDIO_NEUTRAL_MATERIAL_ID: AssetId = AssetId::from_bytes([
    0xdb, 0x91, 0x46, 0x38, 0xd1, 0x5e, 0x4b, 0xcc, 0x87, 0x3e, 0xfd, 0x2c, 0x8e, 0x86, 0xd7, 0x24,
]);

/// A document operation to apply at the next studio frame boundary.
#[derive(Debug)]
pub enum StudioSceneRequest {
    /// Collect the current studio props into a serializable document.
    Snapshot,
    /// Validate this document and replace the active studio world.
    Replace(SceneDocument),
}

/// The successful result of a studio document operation.
#[derive(Debug)]
pub enum StudioSceneResponse {
    /// The current authored props in their outliner order.
    Snapshot(SceneDocument),
    /// The new world is active. Handles from the previous world must be discarded.
    Replaced,
}

/// A scene could not be captured or installed in the studio.
#[derive(Debug, Error)]
pub enum StudioSceneError {
    /// The document violates a persisted scene invariant.
    #[error(transparent)]
    Validation(#[from] SceneValidationError),
    /// A mesh identifier cannot be resolved in the studio catalog.
    #[error("scene object {id} uses unknown studio mesh {asset}")]
    UnknownMesh {
        /// The scene-local object identifier.
        id: u64,
        /// The unresolved asset identifier.
        asset: AssetId,
    },
    /// A material identifier cannot be resolved in the studio catalog.
    #[error("scene object {id} uses unknown studio material {asset}")]
    UnknownMaterial {
        /// The scene-local object identifier.
        id: u64,
        /// The unresolved asset identifier.
        asset: AssetId,
    },
    /// An imported placement requests a role reserved for built-in props.
    #[error("scene object {id} uses unsupported physics role {role:?} for an imported model")]
    ImportedPhysicsRole {
        /// The authored placement identifier.
        id: u64,
        /// The invalid assignment.
        role: ScenePhysicsRole,
    },
    /// An imported placement has coefficients reserved for built-in props.
    #[error("scene object {0} uses physics surface settings reserved for built-in props")]
    ImportedPhysicsSurface(u64),
    /// An imported placement has an explicit mass reserved for built-in props.
    #[error("scene object {0} uses a physics mass reserved for built-in props")]
    ImportedPhysicsMass(u64),
    /// A live prop does not have all of its authored components.
    #[error("studio object {id} is missing {component}")]
    MissingComponent {
        /// The scene-local object identifier.
        id: u64,
        /// The missing component.
        component: &'static str,
    },
    /// A live prop has hierarchy links that version 1 cannot store.
    #[error("studio object {0} is not flat")]
    Hierarchy(u64),
    /// The grouped render entities could not be restored for this scene object.
    #[error("could not place textured model for scene object {0}")]
    ModelPlacement(u64),
    /// An entity could not be allocated in the candidate world.
    #[error(transparent)]
    Spawn(#[from] EntityAllocError),
    /// A component could not be installed or its transform propagated.
    #[error(transparent)]
    Insert(#[from] WorldInsertError),
}

pub(crate) fn is_studio_mesh(id: AssetId) -> bool {
    id == STUDIO_CUBE_MESH_ID || RoundedProp::from_asset(id).is_some()
}

pub(crate) const EDITOR_STUDIO_SRGB: [u8; 3] = [0x9a; 3];

pub(crate) type ImportedMeshes = BTreeMap<AssetId, (MeshRef, Aabb)>;

#[derive(Clone)]
pub(crate) struct StudioAssets {
    pub(crate) cube: MeshRef,
    pub(crate) sphere: MeshRef,
    pub(crate) capsule: MeshRef,
    pub(crate) material: MaterialRef,
}

/// Builds the authored studio scene and its CPU asset catalog without opening a window.
///
/// Keep the returned catalog alive while using the world. Its handles belong to
/// this catalog and the world's studio targets belong to this scene.
///
/// # Errors
///
/// Returns an error if the document is invalid, an asset is unknown, or an
/// entity, component, or derived transform cannot be created.
pub fn studio_world_from_document(
    document: &SceneDocument,
) -> Result<(World, SceneResources), StudioSceneError> {
    let (resources, assets) = studio_catalog(EDITOR_STUDIO_SRGB);
    let world = build_studio_world(document, &assets, &ImportedMeshes::new())?;
    Ok((world, resources))
}

pub(crate) fn studio_catalog(srgb: [u8; 3]) -> (SceneResources, StudioAssets) {
    let mut resources = SceneResources::default();
    let cube = resources.insert_mesh(Mesh::unit_cube());
    let sphere = resources.insert_mesh(crate::studio_sphere_mesh::ball_mesh());
    let capsule = resources.insert_mesh(crate::studio_sphere_mesh::capsule_mesh());
    let material = resources.insert_material(studio_material(srgb));
    (
        resources,
        StudioAssets {
            cube,
            sphere,
            capsule,
            material,
        },
    )
}

pub(crate) fn studio_material(srgb: [u8; 3]) -> Material {
    let [r, g, b] = srgb.map(|byte| f32::from(byte) / 255.0);
    Material {
        base: Color::from_srgba([r, g, b, 1.0]).to_linear_rgba(),
    }
}

pub(crate) fn build_studio_world(
    document: &SceneDocument,
    assets: &StudioAssets,
    imported: &ImportedMeshes,
) -> Result<World, StudioSceneError> {
    build_studio_world_with_models(document, assets, imported, &BTreeMap::new())
}

pub(crate) fn build_studio_world_with_models(
    document: &SceneDocument,
    assets: &StudioAssets,
    imported: &ImportedMeshes,
    models: &BTreeMap<AssetId, Arc<ModelAsset>>,
) -> Result<World, StudioSceneError> {
    document.validate()?;
    let mut world = World::new();
    for (order, object) in document.objects().iter().enumerate() {
        let role = document.physics_roles().get(&object.id).copied();
        let surface = document.physics_surfaces().get(&object.id).copied();
        let mass = document.physics_masses().get(&object.id).copied();
        let rounded = RoundedProp::from_asset(object.mesh);
        let built_in = object.mesh == STUDIO_CUBE_MESH_ID || rounded.is_some();
        if surface.is_some() && !built_in {
            return Err(StudioSceneError::ImportedPhysicsSurface(object.id));
        }
        if mass.is_some() && !built_in {
            return Err(StudioSceneError::ImportedPhysicsMass(object.id));
        }
        if let Some(role) = role
            && role != ScenePhysicsRole::Static
            && !built_in
        {
            return Err(StudioSceneError::ImportedPhysicsRole {
                id: object.id,
                role,
            });
        }
        if object.material != STUDIO_NEUTRAL_MATERIAL_ID {
            return Err(StudioSceneError::UnknownMaterial {
                id: object.id,
                asset: object.material,
            });
        }
        let transform = Transform::try_from(object.transform).map_err(|source| {
            SceneValidationError::InvalidTransform {
                id: object.id,
                source,
            }
        })?;
        if let Some(rounded) = rounded {
            rounded.validate_settings(object.id, transform.scale, role, mass.is_some())?;
        }
        let id = StudioId {
            local: object.id,
            order: order as u64,
        };
        let entity = if !built_in && let Some(asset) = models.get(&object.mesh) {
            spawn_textured_model(
                &mut world,
                object.name.clone(),
                id,
                Arc::clone(asset),
                transform,
            )
            .ok_or(StudioSceneError::ModelPlacement(object.id))?
        } else {
            let entity = world.spawn()?;
            let mesh = if let Some(rounded) = rounded {
                rounded.insert_marker(&mut world, entity)?;
                rounded.mesh(assets)
            } else if object.mesh == STUDIO_CUBE_MESH_ID {
                &assets.cube
            } else {
                let (mesh, bounds) =
                    imported
                        .get(&object.mesh)
                        .ok_or(StudioSceneError::UnknownMesh {
                            id: object.id,
                            asset: object.mesh,
                        })?;
                world.insert(
                    entity,
                    ImportedStudioMesh {
                        id: object.mesh,
                        bounds: *bounds,
                    },
                )?;
                mesh
            };
            world.insert(entity, id)?;
            world.insert(entity, StudioName(object.name.clone()))?;
            world.insert(entity, transform)?;
            world.insert(entity, mesh.clone())?;
            world.insert(entity, assets.material.clone())?;
            entity
        };
        if let Some(role) = role {
            world.insert(entity, role)?;
        }
        if let Some(surface) = surface {
            world.insert(entity, surface)?;
        }
        if let Some(mass) = mass {
            world.insert(entity, mass)?;
        }
    }
    world.resources_mut().insert(assets.clone());
    world.propagate_transforms()?;
    identify_scene(&mut world);
    Ok(world)
}

#[derive(Clone, Copy)]
pub(crate) enum RoundedProp {
    Sphere,
    Capsule,
}

impl RoundedProp {
    fn from_asset(id: AssetId) -> Option<Self> {
        match id {
            STUDIO_SPHERE_MESH_ID => Some(Self::Sphere),
            STUDIO_CAPSULE_MESH_ID => Some(Self::Capsule),
            _ => None,
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn from_entity(world: &World, entity: mythraan_ecs::Entity) -> Option<Self> {
        if world.get::<StudioCapsule>(entity).is_some() {
            Some(Self::Capsule)
        } else if world.get::<StudioSphere>(entity).is_some() {
            Some(Self::Sphere)
        } else {
            None
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn asset_id(self) -> AssetId {
        match self {
            Self::Sphere => STUDIO_SPHERE_MESH_ID,
            Self::Capsule => STUDIO_CAPSULE_MESH_ID,
        }
    }

    pub(crate) fn mesh(self, assets: &StudioAssets) -> &MeshRef {
        match self {
            Self::Sphere => &assets.sphere,
            Self::Capsule => &assets.capsule,
        }
    }

    pub(crate) fn insert_marker(
        self,
        world: &mut World,
        entity: mythraan_ecs::Entity,
    ) -> Result<(), WorldInsertError> {
        match self {
            Self::Sphere => world.insert(entity, StudioSphere).map(drop),
            Self::Capsule => world.insert(entity, StudioCapsule).map(drop),
        }
    }

    pub(crate) fn validate_settings(
        self,
        id: u64,
        scale: Vec3,
        role: Option<ScenePhysicsRole>,
        has_mass: bool,
    ) -> Result<(), StudioSceneError> {
        let [scale_field, role_field, mass_field] = match self {
            Self::Sphere => [
                "unit sphere scale",
                "a supported sphere role (Dynamic or Off)",
                "automatic sphere mass",
            ],
            Self::Capsule => [
                "unit capsule scale",
                "a supported capsule role (Dynamic or Off)",
                "automatic capsule mass",
            ],
        };
        let component = if scale != Vec3::ONE {
            scale_field
        } else if role.is_some_and(|role| role != ScenePhysicsRole::Dynamic) {
            role_field
        } else if has_mass {
            mass_field
        } else {
            return Ok(());
        };
        Err(StudioSceneError::MissingComponent { id, component })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StudioTarget;
    use mythraan_math::transform::GlobalTransform;
    use mythraan_scene::{SceneObject, ScenePhysicsRole};

    #[test]
    fn restores_grouped_models_in_document_order_with_separate_transforms() {
        use mythraan_math::glam::Vec3;
        let (mut resources, assets) = studio_catalog(EDITOR_STUDIO_SRGB);
        let second_mesh = resources.insert_mesh(Mesh::unit_cube());
        let id = AssetId::from_bytes([42; 16]);
        let asset = Arc::new(ModelAsset {
            #[cfg(target_os = "macos")]
            id,
            bounds: Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            },
            parts: vec![
                (assets.cube.clone(), assets.material.clone()),
                (second_mesh, assets.material.clone()),
            ],
        });
        let authored = [
            (8, "Left", id, Vec3::X),
            (9, "Cube", STUDIO_CUBE_MESH_ID, Vec3::ZERO),
            (4, "Right", id, Vec3::Z),
        ];
        let objects = authored
            .iter()
            .map(|&(local, name, mesh, translation)| SceneObject {
                id: local,
                name: name.to_owned(),
                transform: Transform {
                    translation,
                    ..Transform::IDENTITY
                }
                .into(),
                mesh,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            })
            .collect();
        let document = SceneDocument::new(10, objects).unwrap();
        let world = build_studio_world_with_models(
            &document,
            &assets,
            &ImportedMeshes::new(),
            &BTreeMap::from([(id, asset)]),
        )
        .unwrap();
        for ((entity, name), (local, expected, _, translation)) in
            crate::studio_outliner(&world).into_iter().zip(authored)
        {
            assert_eq!(name, expected);
            assert_eq!(world.get::<StudioId>(entity).unwrap().local, local);
            assert_eq!(
                world
                    .get::<GlobalTransform>(entity)
                    .unwrap()
                    .0
                    .transform_point3(Vec3::ZERO),
                translation
            );
        }
        assert_eq!(world.query::<&MeshRef>().count(), 5);
    }

    #[test]
    fn imported_reference_restores_mesh_bounds_and_authored_identity() {
        let (mut resources, assets) = studio_catalog(EDITOR_STUDIO_SRGB);
        let asset = AssetId::from_bytes([7; 16]);
        let mesh = Mesh::unit_cube();
        let bounds = mesh.bounds;
        let reference = resources.insert_mesh(mesh);
        let imported = ImportedMeshes::from([(asset, (reference, bounds))]);
        let document = SceneDocument::new(
            8,
            vec![SceneObject {
                id: 3,
                name: "Imported prop".to_owned(),
                transform: Transform::IDENTITY.into(),
                mesh: asset,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let world = build_studio_world(&document, &assets, &imported).unwrap();
        let (entity, metadata) = world.query::<&ImportedStudioMesh>().next().unwrap();
        assert_eq!(metadata.id, asset);
        assert_eq!(metadata.bounds, bounds);
        assert_eq!(world.get::<StudioId>(entity).unwrap().local, 3);
        assert!(
            resources
                .mesh(world.get::<MeshRef>(entity).unwrap())
                .is_some()
        );
    }

    #[test]
    fn physics_roles_belong_to_imported_placements_and_reject_ineligible_roles() {
        let (mut resources, assets) = studio_catalog(EDITOR_STUDIO_SRGB);
        let asset_id = AssetId::from_bytes([42; 16]);
        let asset = Arc::new(ModelAsset {
            #[cfg(target_os = "macos")]
            id: asset_id,
            bounds: Aabb {
                min: mythraan_math::glam::Vec3::splat(-0.5),
                max: mythraan_math::glam::Vec3::splat(0.5),
            },
            parts: vec![
                (assets.cube.clone(), assets.material.clone()),
                (
                    resources.insert_mesh(Mesh::unit_cube()),
                    assets.material.clone(),
                ),
            ],
        });
        let objects = [7, 2].map(|id| SceneObject {
            id,
            name: format!("Platform {id}"),
            transform: Transform::IDENTITY.into(),
            mesh: asset_id,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        });
        let models = BTreeMap::from([(asset_id, asset)]);
        let build = |role| {
            let document = SceneDocument::new(8, objects.to_vec())
                .unwrap()
                .with_physics_roles([(2, role)])
                .unwrap();
            build_studio_world_with_models(&document, &assets, &ImportedMeshes::new(), &models)
        };
        let world = build(ScenePhysicsRole::Static).unwrap();
        let (entity, role) = world.query::<&ScenePhysicsRole>().next().unwrap();
        assert_eq!(*role, ScenePhysicsRole::Static);
        assert_eq!(world.get::<StudioId>(entity).unwrap().local, 2);
        assert_eq!(world.query::<&ScenePhysicsRole>().count(), 1);
        for invalid in [ScenePhysicsRole::Dynamic, ScenePhysicsRole::Lift] {
            assert!(build(invalid).is_err());
        }
    }

    #[test]
    fn history_headless_world_resolves_studio_props_with_assets() {
        let document = SceneDocument::new(
            9,
            vec![SceneObject {
                id: 8,
                name: "Cube".to_owned(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (world, resources) = studio_world_from_document(&document).unwrap();
        let (entity, transform) = world.query::<&GlobalTransform>().next().unwrap();
        assert_eq!(transform.0, Transform::IDENTITY.to_matrix());
        let target = StudioTarget::capture(&world, entity).unwrap();
        assert_eq!(target.resolve(&world), Some(entity));
        assert!(
            resources
                .mesh(world.get::<MeshRef>(entity).unwrap())
                .is_some()
        );
        assert!(
            resources
                .material(world.get::<MaterialRef>(entity).unwrap())
                .is_some()
        );
    }
}
