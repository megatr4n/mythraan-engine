use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    SCENE_FORMAT_VERSION, SceneDocument, SceneObject, ScenePhysicsMass, ScenePhysicsRole,
    ScenePhysicsSurface, SceneValidationError,
    document::{MASS_FORMAT_VERSION, PHYSICS_FORMAT_VERSION, SURFACE_FORMAT_VERSION},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SceneFile<Objects> {
    format_version: u32,
    next_local_id: u64,
    objects: Objects,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PhysicsSceneFile<Objects> {
    format_version: u32,
    next_local_id: u64,
    objects: Objects,
    physics_roles: Vec<(u64, ScenePhysicsRole)>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SurfaceSceneFile<Objects> {
    format_version: u32,
    next_local_id: u64,
    objects: Objects,
    physics_roles: Vec<(u64, ScenePhysicsRole)>,
    physics_surfaces: Vec<(u64, ScenePhysicsSurface)>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MassSceneFile<Objects> {
    format_version: u32,
    next_local_id: u64,
    objects: Objects,
    physics_roles: Vec<(u64, ScenePhysicsRole)>,
    physics_surfaces: Vec<(u64, ScenePhysicsSurface)>,
    physics_masses: Vec<(u64, ScenePhysicsMass)>,
}

#[derive(Deserialize)]
struct SceneHeader {
    format_version: u32,
}

impl SceneDocument {
    /// Parses and validates the UTF-8 bytes of a versioned `.scene.ron` document.
    ///
    /// Asset identities are read as stored. Resolve the references when building the world.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed RON, an unsupported version, or invalid scene data.
    pub fn from_ron(bytes: &[u8]) -> Result<Self, SceneCodecError> {
        let parse = |source| SceneCodecError::Parse(Box::new(source));
        let header: SceneHeader = ron::de::from_bytes(bytes).map_err(parse)?;
        match header.format_version {
            SCENE_FORMAT_VERSION => {
                let file: SceneFile<Vec<SceneObject>> =
                    ron::de::from_bytes(bytes).map_err(parse)?;
                Ok(Self::new(file.next_local_id, file.objects)?)
            }
            PHYSICS_FORMAT_VERSION => {
                let file: PhysicsSceneFile<Vec<SceneObject>> =
                    ron::de::from_bytes(bytes).map_err(parse)?;
                Ok(Self::new(file.next_local_id, file.objects)?
                    .with_physics_roles(file.physics_roles)?)
            }
            SURFACE_FORMAT_VERSION => {
                let file: SurfaceSceneFile<Vec<SceneObject>> =
                    ron::de::from_bytes(bytes).map_err(parse)?;
                Ok(Self::new(file.next_local_id, file.objects)?
                    .with_physics_roles(file.physics_roles)?
                    .with_physics_surfaces(file.physics_surfaces)?)
            }
            MASS_FORMAT_VERSION => {
                let file: MassSceneFile<Vec<SceneObject>> =
                    ron::de::from_bytes(bytes).map_err(parse)?;
                Ok(Self::new(file.next_local_id, file.objects)?
                    .with_physics_roles(file.physics_roles)?
                    .with_physics_surfaces(file.physics_surfaces)?
                    .with_physics_masses(file.physics_masses)?)
            }
            version => Err(SceneValidationError::UnsupportedVersion(version).into()),
        }
    }

    /// Writes pretty-printed RON in document order with LF line endings.
    ///
    /// # Errors
    ///
    /// Returns an error if validation or serialization fails.
    pub fn to_ron(&self) -> Result<String, SceneCodecError> {
        self.validate()?;
        let pretty = PrettyConfig::new().new_line("\n");
        let roles = || {
            self.physics_roles()
                .iter()
                .map(|(&id, &role)| (id, role))
                .collect()
        };
        let surfaces = || {
            let default = ScenePhysicsSurface::default();
            self.physics_surfaces()
                .iter()
                .filter_map(|(&id, &surface)| (surface != default).then_some((id, surface)))
                .collect()
        };
        let version = self.required_version();
        let mut text = if version == SCENE_FORMAT_VERSION {
            let file = SceneFile {
                format_version: SCENE_FORMAT_VERSION,
                next_local_id: self.next_local_id(),
                objects: self.objects(),
            };
            ron::ser::to_string_pretty(&file, pretty)?
        } else if version == PHYSICS_FORMAT_VERSION {
            let file = PhysicsSceneFile {
                format_version: PHYSICS_FORMAT_VERSION,
                next_local_id: self.next_local_id(),
                objects: self.objects(),
                physics_roles: roles(),
            };
            ron::ser::to_string_pretty(&file, pretty)?
        } else if version == SURFACE_FORMAT_VERSION {
            let file = SurfaceSceneFile {
                format_version: SURFACE_FORMAT_VERSION,
                next_local_id: self.next_local_id(),
                objects: self.objects(),
                physics_roles: roles(),
                physics_surfaces: surfaces(),
            };
            ron::ser::to_string_pretty(&file, pretty)?
        } else {
            let file = MassSceneFile {
                format_version: MASS_FORMAT_VERSION,
                next_local_id: self.next_local_id(),
                objects: self.objects(),
                physics_roles: roles(),
                physics_surfaces: surfaces(),
                physics_masses: self
                    .physics_masses()
                    .iter()
                    .map(|(&id, &mass)| (id, mass))
                    .collect(),
            };
            ron::ser::to_string_pretty(&file, pretty)?
        };
        text.push('\n');
        Ok(text)
    }
}

/// A failure to decode or encode a source scene document.
#[derive(Debug, Error)]
pub enum SceneCodecError {
    /// The source text cannot be parsed as a scene file.
    #[error("invalid scene RON: {0}")]
    Parse(#[source] Box<ron::error::SpannedError>),
    /// The parsed or edited document violates a scene invariant.
    #[error(transparent)]
    Invalid(#[from] SceneValidationError),
    /// An error occurred while writing a document to RON.
    #[error("could not encode scene RON: {0}")]
    Encode(#[from] ron::Error),
}
