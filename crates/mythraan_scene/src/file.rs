use std::io;

use mythraan_core::vfs::DirVfs;
use thiserror::Error;

use crate::{SceneCodecError, SceneDocument};

const MAX_SCENE_BYTES: usize = 8 * 1024 * 1024;

impl SceneDocument {
    /// Reads and validates a `.scene.ron` file under the supplied directory mount.
    ///
    /// Use a relative, slash-separated path. The file may be at most 8 MiB.
    ///
    /// # Errors
    /// Returns an error for an invalid path, an unreadable or oversize file, or an
    /// invalid document.
    pub fn load(vfs: &DirVfs, path: &str) -> Result<Self, SceneFileError> {
        require_scene_suffix(path)?;
        let bytes = match vfs.read_bounded(path, MAX_SCENE_BYTES) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                return Err(SceneFileError::TooLarge(path.into()));
            }
            Err(source) => {
                return Err(SceneFileError::Read {
                    path: path.into(),
                    source,
                });
            }
        };
        Self::from_ron(&bytes).map_err(|source| SceneFileError::Decode {
            path: path.into(),
            source,
        })
    }

    /// Validates and atomically saves a `.scene.ron` file under the directory mount.
    ///
    /// Use a relative, slash-separated path with an existing parent directory. The
    /// encoded file must fit the same 8 MiB limit as a loaded file.
    ///
    /// # Errors
    /// Returns an error for an invalid path, invalid or oversize scene data, or a
    /// failed write. Existing contents remain intact until the replacement succeeds.
    pub fn save(&self, vfs: &DirVfs, path: &str) -> Result<(), SceneFileError> {
        require_scene_suffix(path)?;
        let text = self.to_ron().map_err(|source| SceneFileError::Encode {
            path: path.into(),
            source,
        })?;
        if text.len() > MAX_SCENE_BYTES {
            return Err(SceneFileError::TooLarge(path.into()));
        }
        vfs.write_atomic(path, text.as_bytes())
            .map_err(|source| SceneFileError::Write {
                path: path.into(),
                source,
            })
    }
}

fn require_scene_suffix(path: &str) -> Result<(), SceneFileError> {
    if !path.ends_with(".scene.ron") {
        return Err(SceneFileError::InvalidExtension(path.into()));
    }
    Ok(())
}

/// A failure to open or save a scene source file.
#[derive(Debug, Error)]
pub enum SceneFileError {
    /// The requested path lacks the `.scene.ron` suffix.
    #[error("expected a .scene.ron path, got {0:?}")]
    InvalidExtension(String),
    /// The stored or encoded file exceeds the supported size.
    #[error("scene at {0:?} exceeds the {MAX_SCENE_BYTES}-byte limit")]
    TooLarge(String),
    /// The filesystem could not read the scene.
    #[error("could not read scene at {path:?}: {source}")]
    Read {
        /// The virtual scene path.
        path: String,
        /// The underlying filesystem error.
        #[source]
        source: io::Error,
    },
    /// The file contains malformed or invalid scene data.
    #[error("could not decode scene at {path:?}: {source}")]
    Decode {
        /// The virtual scene path.
        path: String,
        /// The parse or validation error.
        #[source]
        source: SceneCodecError,
    },
    /// The authored scene could not be validated or serialized.
    #[error("could not encode scene for {path:?}: {source}")]
    Encode {
        /// The virtual scene path.
        path: String,
        /// The validation or serialization error.
        #[source]
        source: SceneCodecError,
    },
    /// The filesystem could not publish the saved scene.
    #[error("could not save scene at {path:?}: {source}")]
    Write {
        /// The virtual scene path.
        path: String,
        /// The underlying filesystem error.
        #[source]
        source: io::Error,
    },
}
