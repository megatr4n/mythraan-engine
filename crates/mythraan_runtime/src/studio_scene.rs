use mythraan_core::asset_id::AssetId;
use mythraan_ecs::{EntityAllocError, WorldInsertError};
use mythraan_scene::{SceneDocument, SceneValidationError};
use thiserror::Error;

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
    /// An entity could not be allocated in the candidate world.
    #[error(transparent)]
    Spawn(#[from] EntityAllocError),
    /// A component could not be installed or its transform propagated.
    #[error(transparent)]
    Insert(#[from] WorldInsertError),
}
