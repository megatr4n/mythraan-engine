use std::{io, path::Path};

use mythraan_core::vfs::DirVfs;
use thiserror::Error;

use crate::{AssetMetadata, AssetMetadataError};

const MAX_METADATA_BYTES: usize = 4096;

/// Reads the sidecar for a relative GLB path in the project mount.
///
/// The source is not opened. This can also read the identity of a missing source.
///
/// # Errors
/// Returns an error for invalid paths, missing sidecars, files larger than 4 KiB,
/// or invalid metadata.
pub fn load_glb_metadata(mount: &DirVfs, path: &str) -> Result<AssetMetadata, GlbMetadataError> {
    read_metadata(mount, &metadata_path(path)?)
}

fn metadata_path(path: &str) -> Result<String, GlbMetadataError> {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    let extension = Path::new(name).extension().and_then(|value| value.to_str());
    if !extension.is_some_and(|value| value.eq_ignore_ascii_case("glb")) {
        return Err(GlbMetadataError::NotGlb(path.into()));
    }
    Ok(format!("{path}.meta"))
}

fn read_metadata(mount: &DirVfs, sidecar: &str) -> Result<AssetMetadata, GlbMetadataError> {
    let bytes = mount
        .read_bounded(sidecar, MAX_METADATA_BYTES)
        .map_err(|source| GlbMetadataError::Read {
            path: sidecar.into(),
            source,
        })?;
    AssetMetadata::from_ron(&bytes).map_err(|source| GlbMetadataError::Decode {
        path: sidecar.into(),
        source,
    })
}

/// A GLB asset sidecar could not be loaded or assigned.
#[derive(Debug, Error)]
pub enum GlbMetadataError {
    /// The requested source name has no GLB extension.
    #[error("expected a GLB source path, got '{0}'")]
    NotGlb(String),
    /// The sidecar could not be read through the project mount.
    #[error("could not read asset metadata '{path}': {source}")]
    Read {
        /// Virtual path of the sidecar.
        path: String,
        /// Underlying mount or I/O failure.
        source: io::Error,
    },
    /// The sidecar format is invalid or unsupported.
    #[error("could not decode asset metadata '{path}': {source}")]
    Decode {
        /// Virtual path of the sidecar.
        path: String,
        /// Underlying format error.
        source: AssetMetadataError,
    },
}
