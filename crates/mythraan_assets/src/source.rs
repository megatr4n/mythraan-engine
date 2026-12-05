use std::io;

use mythraan_core::vfs::DirVfs;
use thiserror::Error;

use crate::{GlbError, StaticMesh, decode_static_glb, glb::MAX_GLB_BYTES};

/// A model could not be read or decoded from the project mount.
#[derive(Debug, Error)]
pub enum GlbLoadError {
    /// The source could not be read through the directory mount.
    #[error("could not read GLB '{path}': {source}")]
    Read {
        /// Requested virtual path.
        path: String,
        /// Underlying mount or I/O failure.
        source: io::Error,
    },
    /// The file bytes could not be imported as static geometry.
    #[error("could not import GLB '{path}': {source}")]
    Decode {
        /// Requested virtual path.
        path: String,
        /// Underlying model validation failure.
        source: GlbError,
    },
}

/// Imports a binary model at a relative virtual path in an existing project mount.
///
/// # Errors
/// Returns a read error for an inaccessible path or a file larger than 16 MiB.
/// Returns a decode error for malformed or unsupported geometry.
pub fn load_static_glb(mount: &DirVfs, path: &str) -> Result<StaticMesh, GlbLoadError> {
    let bytes = mount
        .read_bounded(path, MAX_GLB_BYTES)
        .map_err(|source| GlbLoadError::Read {
            path: path.into(),
            source,
        })?;
    decode_static_glb(&bytes).map_err(|source| GlbLoadError::Decode {
        path: path.into(),
        source,
    })
}
