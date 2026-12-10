use std::{collections::BTreeMap, sync::Arc};

use mythraan_core::asset_id::AssetId;
use mythraan_ecs::{EntityAllocError, World, WorldInsertError};
use mythraan_math::{aabb::Aabb, color::Color, transform::Transform};
use mythraan_render::scene::{Material, MaterialRef, Mesh, MeshRef, SceneResources};
use mythraan_scene::{SceneDocument, SceneValidationError};
use thiserror::Error;

use crate::{
    studio_edit::{ImportedStudioMesh, ModelAsset, StudioId, StudioName, spawn_textured_model},
    studio_target::identify_scene,
};

/// Asset identifier for the built-in studio cube, including its scaled prop templates.
pub const STUDIO_CUBE_MESH_ID: AssetId = AssetId::from_bytes([
    0xb5, 0x05, 0x10, 0xd1, 0x63, 0x11, 0x4d, 0x63, 0xb9, 0xe4, 0x06, 0x08, 0xca, 0x7e, 0x91, 0xf3,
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

pub(crate) const EDITOR_STUDIO_SRGB: [u8; 3] = [0x9a; 3];

pub(crate) type ImportedMeshes = BTreeMap<AssetId, (MeshRef, Aabb)>;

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
    let (resources, mesh, material) = studio_catalog(EDITOR_STUDIO_SRGB);
    let world = build_studio_world(document, &mesh, &material, &ImportedMeshes::new())?;
    Ok((world, resources))
}

pub(crate) fn studio_catalog(srgb: [u8; 3]) -> (SceneResources, MeshRef, MaterialRef) {
    let mut resources = SceneResources::default();
    let mesh = resources.insert_mesh(Mesh::unit_cube());
    let material = resources.insert_material(studio_material(srgb));
    (resources, mesh, material)
}

pub(crate) fn studio_material(srgb: [u8; 3]) -> Material {
    let [r, g, b] = srgb.map(|byte| f32::from(byte) / 255.0);
    Material {
        base: Color::from_srgba([r, g, b, 1.0]).to_linear_rgba(),
    }
}

pub(crate) fn build_studio_world(
    document: &SceneDocument,
    mesh: &MeshRef,
    material: &MaterialRef,
    imported: &ImportedMeshes,
) -> Result<World, StudioSceneError> {
    build_studio_world_with_models(document, mesh, material, imported, &BTreeMap::new())
}

pub(crate) fn build_studio_world_with_models(
    document: &SceneDocument,
    mesh: &MeshRef,
    material: &MaterialRef,
    imported: &ImportedMeshes,
    models: &BTreeMap<AssetId, Arc<ModelAsset>>,
) -> Result<World, StudioSceneError> {
    document.validate()?;
    let mut world = World::new();
    for (order, object) in document.objects().iter().enumerate() {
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
        let id = StudioId {
            local: object.id,
            order: order as u64,
        };
        if let Some(asset) = models.get(&object.mesh) {
            spawn_textured_model(
                &mut world,
                object.name.clone(),
                id,
                Arc::clone(asset),
                transform,
            )
            .ok_or(StudioSceneError::ModelPlacement(object.id))?;
            continue;
        }
        let (mesh, metadata) = if object.mesh == STUDIO_CUBE_MESH_ID {
            (mesh, None)
        } else {
            let (mesh, bounds) =
                imported
                    .get(&object.mesh)
                    .ok_or(StudioSceneError::UnknownMesh {
                        id: object.id,
                        asset: object.mesh,
                    })?;
            (
                mesh,
                Some(ImportedStudioMesh {
                    id: object.mesh,
                    bounds: *bounds,
                }),
            )
        };
        let entity = world.spawn()?;
        world.insert(entity, id)?;
        world.insert(entity, StudioName(object.name.clone()))?;
        world.insert(entity, transform)?;
        world.insert(entity, mesh.clone())?;
        if let Some(metadata) = metadata {
            world.insert(entity, metadata)?;
        }
        world.insert(entity, material.clone())?;
    }
    world.propagate_transforms()?;
    identify_scene(&mut world);
    Ok(world)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StudioTarget;
    use mythraan_math::transform::GlobalTransform;
    use mythraan_scene::SceneObject;

    #[test]
    fn restores_grouped_models_in_document_order_with_separate_transforms() {
        use mythraan_math::glam::Vec3;
        let (mut resources, mesh, material) = studio_catalog(EDITOR_STUDIO_SRGB);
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
                (mesh.clone(), material.clone()),
                (second_mesh, material.clone()),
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
            &mesh,
            &material,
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
        let (mut resources, cube, material) = studio_catalog(EDITOR_STUDIO_SRGB);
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
        let world = build_studio_world(&document, &cube, &material, &imported).unwrap();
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
