use std::collections::BTreeSet;

use mythraan_core::prelude::AssetId;
use mythraan_math::transform::Transform;
use mythraan_reflect::Reflect;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{LocalTransformRecord, TransformRecordError};

/// Current source scene format version.
pub const SCENE_FORMAT_VERSION: u32 = 1;

/// One flat scene object with stable references to its geometry and material.
#[derive(Clone, Debug, PartialEq, Reflect, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneObject {
    /// Nonzero identifier unique within the scene.
    pub id: u64,
    /// Display name in the editor.
    pub name: String,
    /// Local position, orientation, and scale.
    pub transform: LocalTransformRecord,
    /// Stable identifier of the mesh asset.
    pub mesh: AssetId,
    /// Stable identifier of the material asset.
    pub material: AssetId,
}

/// The authored objects of a scene in their display order.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct SceneDocument {
    format_version: u32,
    next_local_id: u64,
    objects: Vec<SceneObject>,
}

impl SceneDocument {
    /// Constructs a version-1 document and validates its object data.
    ///
    /// An empty document starts with `next_local_id` set to 1.
    /// Preserve the next ID across saves even after deleting objects.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid identifiers or transforms.
    pub fn new(
        next_local_id: u64,
        objects: Vec<SceneObject>,
    ) -> Result<Self, SceneValidationError> {
        let document = Self {
            format_version: SCENE_FORMAT_VERSION,
            next_local_id,
            objects,
        };
        document.validate()?;
        Ok(document)
    }

    /// Returns the version stored in this document.
    #[must_use]
    pub const fn format_version(&self) -> u32 {
        self.format_version
    }

    /// Returns the next local ID in the document's allocation sequence.
    #[must_use]
    pub const fn next_local_id(&self) -> u64 {
        self.next_local_id
    }

    /// Returns the objects in their authored order.
    #[must_use]
    pub fn objects(&self) -> &[SceneObject] {
        &self.objects
    }

    /// Validates the document, including edits made through reflected fields.
    ///
    /// Asset references are resolved by the scene loader.
    ///
    /// # Errors
    ///
    /// Returns the first unsupported version, invalid ID, or invalid transform.
    pub fn validate(&self) -> Result<(), SceneValidationError> {
        require_current_version(self.format_version)?;
        if self.next_local_id == 0 {
            return Err(SceneValidationError::ZeroNextId);
        }
        let mut ids = BTreeSet::new();
        for object in &self.objects {
            if object.id == 0 || object.id >= self.next_local_id {
                return Err(SceneValidationError::InvalidObjectId {
                    id: object.id,
                    next_local_id: self.next_local_id,
                });
            }
            if !ids.insert(object.id) {
                return Err(SceneValidationError::DuplicateObjectId(object.id));
            }
            Transform::try_from(object.transform).map_err(|source| {
                SceneValidationError::InvalidTransform {
                    id: object.id,
                    source,
                }
            })?;
        }
        Ok(())
    }
}

pub(super) fn require_current_version(version: u32) -> Result<(), SceneValidationError> {
    if version != SCENE_FORMAT_VERSION {
        return Err(SceneValidationError::UnsupportedVersion(version));
    }
    Ok(())
}

/// An invalid version or value in a source scene document.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum SceneValidationError {
    /// The declared version is unavailable in this build.
    #[error("unsupported scene format version {0} (expected {SCENE_FORMAT_VERSION})")]
    UnsupportedVersion(u32),
    /// The allocation sequence must use nonzero IDs.
    #[error("next_local_id must be nonzero")]
    ZeroNextId,
    /// An object ID falls outside the already allocated range.
    #[error("scene object ID {id} must be nonzero and below next_local_id {next_local_id}")]
    InvalidObjectId {
        /// The invalid object ID.
        id: u64,
        /// The allocation sequence's next ID.
        next_local_id: u64,
    },
    /// A scene cannot contain two objects with the same ID.
    #[error("duplicate scene object ID {0}")]
    DuplicateObjectId(u64),
    /// The object has a transform that cannot be used by the scene.
    #[error("invalid transform for scene object {id}: {source}")]
    InvalidTransform {
        /// The object with invalid transform data.
        id: u64,
        /// The violated transform invariant.
        #[source]
        source: TransformRecordError,
    },
}
