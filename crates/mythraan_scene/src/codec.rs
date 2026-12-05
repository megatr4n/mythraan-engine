use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{SceneDocument, SceneObject, SceneValidationError, document::require_current_version};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SceneFile<Objects> {
    format_version: u32,
    next_local_id: u64,
    objects: Objects,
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
        let file: SceneFile<Vec<SceneObject>> = ron::de::from_bytes(bytes).or_else(|source| {
            // A different version may have a different body. Recover only its declared version.
            if let Ok(header) = ron::de::from_bytes::<SceneHeader>(bytes) {
                require_current_version(header.format_version)?;
            }
            Err(SceneCodecError::Parse(Box::new(source)))
        })?;
        require_current_version(file.format_version)?;
        Ok(Self::new(file.next_local_id, file.objects)?)
    }

    /// Writes pretty-printed RON in document order with LF line endings.
    ///
    /// # Errors
    ///
    /// Returns an error if validation or serialization fails.
    pub fn to_ron(&self) -> Result<String, SceneCodecError> {
        self.validate()?;
        let file = SceneFile {
            format_version: self.format_version(),
            next_local_id: self.next_local_id(),
            objects: self.objects(),
        };
        let mut text = ron::ser::to_string_pretty(&file, PrettyConfig::new().new_line("\n"))?;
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
