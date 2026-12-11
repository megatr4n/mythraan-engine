use std::collections::{BTreeMap, BTreeSet};

use mythraan_core::prelude::AssetId;
use mythraan_math::transform::Transform;
use mythraan_reflect::Reflect;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{LocalTransformRecord, ScenePhysicsMass, ScenePhysicsSurface, TransformRecordError};

/// Source scene format version for documents without authored physics data.
pub const SCENE_FORMAT_VERSION: u32 = 1;
pub(super) const PHYSICS_FORMAT_VERSION: u32 = 2;
pub(super) const SURFACE_FORMAT_VERSION: u32 = 3;
pub(super) const MASS_FORMAT_VERSION: u32 = 4;

/// An authored assignment for the Studio physics preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Reflect, Deserialize, Serialize)]
pub enum ScenePhysicsRole {
    /// A body moved by the simulation.
    Dynamic,
    /// An immovable collider.
    Static,
    /// A platform driven by the existing lift preset.
    Lift,
}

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
    physics_roles: BTreeMap<u64, ScenePhysicsRole>,
    physics_surfaces: BTreeMap<u64, ScenePhysicsSurface>,
    physics_masses: BTreeMap<u64, ScenePhysicsMass>,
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
            physics_roles: BTreeMap::new(),
            physics_surfaces: BTreeMap::new(),
            physics_masses: BTreeMap::new(),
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

    /// Returns explicit physics roles keyed by scene-local object ID.
    #[must_use]
    pub const fn physics_roles(&self) -> &BTreeMap<u64, ScenePhysicsRole> {
        &self.physics_roles
    }

    /// Replaces the role table and selects the format required by the authored data.
    ///
    /// # Errors
    ///
    /// Returns an error for repeated assignments or invalid scene data.
    pub fn with_physics_roles(
        mut self,
        roles: impl IntoIterator<Item = (u64, ScenePhysicsRole)>,
    ) -> Result<Self, SceneValidationError> {
        self.physics_roles.clear();
        for (id, role) in roles {
            if self.physics_roles.insert(id, role).is_some() {
                return Err(SceneValidationError::DuplicatePhysicsRole(id));
            }
        }
        self.format_version = self.required_version();
        self.validate()?;
        Ok(self)
    }

    /// Returns non-default coefficients keyed by scene-local object ID.
    #[must_use]
    pub const fn physics_surfaces(&self) -> &BTreeMap<u64, ScenePhysicsSurface> {
        &self.physics_surfaces
    }

    /// Replaces the surface table. Default coefficients are omitted on save.
    ///
    /// # Errors
    ///
    /// Returns an error for duplicate IDs, absent objects, or invalid coefficients.
    pub fn with_physics_surfaces(
        mut self,
        surfaces: impl IntoIterator<Item = (u64, ScenePhysicsSurface)>,
    ) -> Result<Self, SceneValidationError> {
        self.physics_surfaces.clear();
        for (id, surface) in surfaces {
            if self.physics_surfaces.insert(id, surface).is_some() {
                return Err(SceneValidationError::DuplicatePhysicsSurface(id));
            }
        }
        self.format_version = self.required_version();
        self.validate()?;
        self.physics_surfaces
            .retain(|_, surface| *surface != ScenePhysicsSurface::default());
        self.format_version = self.required_version();
        Ok(self)
    }

    /// Returns the explicit masses keyed by scene-local object ID.
    #[must_use]
    pub const fn physics_masses(&self) -> &BTreeMap<u64, ScenePhysicsMass> {
        &self.physics_masses
    }

    /// Replaces the explicit mass table and selects the required format.
    ///
    /// # Errors
    ///
    /// Returns an error for repeated IDs, absent objects, or invalid masses.
    pub fn with_physics_masses(
        mut self,
        masses: impl IntoIterator<Item = (u64, ScenePhysicsMass)>,
    ) -> Result<Self, SceneValidationError> {
        self.physics_masses.clear();
        for (id, mass) in masses {
            if self.physics_masses.insert(id, mass).is_some() {
                return Err(SceneValidationError::DuplicatePhysicsMass(id));
            }
        }
        self.format_version = self.required_version();
        self.validate()?;
        Ok(self)
    }

    pub(super) fn required_version(&self) -> u32 {
        if !self.physics_masses.is_empty() {
            MASS_FORMAT_VERSION
        } else if self
            .physics_surfaces
            .values()
            .any(|surface| *surface != ScenePhysicsSurface::default())
        {
            SURFACE_FORMAT_VERSION
        } else if self.physics_roles.is_empty() {
            SCENE_FORMAT_VERSION
        } else {
            PHYSICS_FORMAT_VERSION
        }
    }

    /// Validates the document, including edits made through reflected fields.
    ///
    /// Asset references are resolved by the scene loader.
    ///
    /// # Errors
    ///
    /// Returns the first unsupported version, invalid ID, or invalid transform.
    pub fn validate(&self) -> Result<(), SceneValidationError> {
        if !matches!(
            self.format_version,
            SCENE_FORMAT_VERSION
                | PHYSICS_FORMAT_VERSION
                | SURFACE_FORMAT_VERSION
                | MASS_FORMAT_VERSION
        ) {
            return Err(SceneValidationError::UnsupportedVersion(
                self.format_version,
            ));
        }
        if self.format_version == SCENE_FORMAT_VERSION && !self.physics_roles.is_empty() {
            return Err(SceneValidationError::PhysicsRolesRequireV2);
        }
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
        for id in self.physics_roles.keys() {
            if !ids.contains(id) {
                return Err(SceneValidationError::OrphanPhysicsRole(*id));
            }
        }
        for (&id, &surface) in &self.physics_surfaces {
            if !ids.contains(&id) {
                return Err(SceneValidationError::OrphanPhysicsSurface(id));
            }
            if let Some(field) = surface.invalid_field() {
                return Err(SceneValidationError::InvalidPhysicsSurface { id, field });
            }
        }
        for (&id, &mass) in &self.physics_masses {
            if !ids.contains(&id) {
                return Err(SceneValidationError::OrphanPhysicsMass(id));
            }
            if ScenePhysicsMass::new(mass.kilograms()).is_none() {
                return Err(SceneValidationError::InvalidPhysicsMass(id));
            }
        }
        if self.format_version < MASS_FORMAT_VERSION && !self.physics_masses.is_empty() {
            return Err(SceneValidationError::PhysicsMassesRequireV4);
        }
        if self.format_version < self.required_version() {
            return Err(SceneValidationError::PhysicsSurfacesRequireV3);
        }
        Ok(())
    }
}

/// An invalid version or value in a source scene document.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum SceneValidationError {
    /// The declared version is unavailable in this build.
    #[error("unsupported scene format version {0} (expected 1, 2, 3, or 4)")]
    UnsupportedVersion(u32),
    /// The document contains roles but declares the legacy format.
    #[error("physics roles require scene format version 2")]
    PhysicsRolesRequireV2,
    /// Multiple physics role assignments refer to one object.
    #[error("duplicate physics role for scene object {0}")]
    DuplicatePhysicsRole(u64),
    /// A physics role refers to a missing object.
    #[error("physics role refers to missing scene object {0}")]
    OrphanPhysicsRole(u64),
    /// The document contains non-default coefficients and declares a legacy format.
    #[error("physics surfaces require scene format version 3")]
    PhysicsSurfacesRequireV3,
    /// Multiple coefficient records refer to one object.
    #[error("duplicate physics surface for scene object {0}")]
    DuplicatePhysicsSurface(u64),
    /// A coefficient record refers to a missing object.
    #[error("physics surface refers to missing scene object {0}")]
    OrphanPhysicsSurface(u64),
    /// An authored coefficient is outside the accepted range.
    #[error("invalid {field} for scene object {id}: expected a finite value from 0 to 1")]
    InvalidPhysicsSurface {
        /// The authored placement identifier.
        id: u64,
        /// The invalid coefficient.
        field: &'static str,
    },
    /// The document contains masses but declares a legacy version.
    #[error("physics masses require scene format version 4")]
    PhysicsMassesRequireV4,
    /// Multiple masses refer to one object.
    #[error("duplicate physics mass for scene object {0}")]
    DuplicatePhysicsMass(u64),
    /// A mass refers to a missing object.
    #[error("physics mass refers to missing scene object {0}")]
    OrphanPhysicsMass(u64),
    /// An authored mass is outside the accepted range.
    #[error("invalid mass for scene object {0}: expected a finite value from 0.10 to 100 kg")]
    InvalidPhysicsMass(u64),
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
