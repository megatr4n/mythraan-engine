use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    io,
    path::Path,
};

use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use thiserror::Error;

use crate::{
    AssetImport, AssetMetadata, AssetMetadataError, GlbLoadError, StaticModel,
    load_static_model_glb,
};

const MAX_METADATA_BYTES: usize = 4096;

/// Finds project-relative GLB paths for the requested stable asset IDs.
///
/// Discovery uses regular sidecars and skips the private project directories
/// `.git`, `.planning`, `.agents`, and `.codex`. Invalid sidecars are ignored.
/// Missing IDs are absent from the result. Callers still validate the source file.
///
/// # Errors
/// Returns an error if the mount cannot be listed or a requested ID is ambiguous.
pub fn locate_glb_assets(
    mount: &DirVfs,
    wanted: &BTreeSet<AssetId>,
) -> Result<BTreeMap<AssetId, String>, GlbCatalogError> {
    let mut assets = BTreeMap::new();
    if wanted.is_empty() {
        return Ok(assets);
    }
    for sidecar in mount.files_with_suffix(".meta", &[".git", ".planning", ".agents", ".codex"])? {
        let Some(path) = sidecar.strip_suffix(".meta") else {
            continue;
        };
        if metadata_path(path).is_err() {
            continue;
        }
        let Ok(metadata) = read_metadata(mount, &sidecar) else {
            continue;
        };
        let id = metadata.asset_id();
        if !wanted.contains(&id) {
            continue;
        }
        match assets.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(path.to_owned());
            }
            Entry::Occupied(entry) => {
                return Err(GlbCatalogError::Duplicate {
                    id,
                    first: entry.get().clone(),
                    second: path.to_owned(),
                });
            }
        }
    }
    Ok(assets)
}

/// A GLB asset lookup could not produce an unambiguous source path.
#[derive(Debug, Error)]
pub enum GlbCatalogError {
    /// The project directory could not be listed.
    #[error("could not list the project's asset metadata: {0}")]
    List(#[from] io::Error),
    /// Two sidecars claim the same requested ID.
    #[error("GLB asset {id} is ambiguous: '{first}' and '{second}'")]
    Duplicate {
        /// Requested asset ID.
        id: AssetId,
        /// First candidate in virtual path order.
        first: String,
        /// Second candidate in virtual path order.
        second: String,
    },
}

/// Validated static geometry and its persistent identity.
#[derive(Debug)]
pub struct ImportedGlb {
    /// All parts in the selected GLB scene.
    pub model: StaticModel,
    /// Metadata loaded from or assigned to the source sidecar.
    pub metadata: AssetMetadata,
}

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

/// Imports a GLB and assigns metadata if its sidecar is missing.
///
/// Supply a fresh, project-unique `AssetId`. An existing sidecar takes
/// precedence, including when another importer creates it concurrently.
/// Move the source and its sidecar together to retain its identity.
///
/// # Errors
/// Returns an error if the source is invalid or if its metadata cannot be
/// read or created. An invalid existing sidecar is preserved.
pub fn import_glb_asset(
    mount: &DirVfs,
    path: &str,
    fresh_id: AssetId,
) -> Result<ImportedGlb, GlbMetadataError> {
    let sidecar = metadata_path(path)?;
    let model = load_static_model_glb(mount, path)?;
    let metadata = match read_metadata(mount, &sidecar) {
        Err(GlbMetadataError::Read { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            assign_metadata(mount, &sidecar, fresh_id)?
        }
        result => result?,
    };
    Ok(ImportedGlb { model, metadata })
}

fn assign_metadata(
    mount: &DirVfs,
    sidecar: &str,
    fresh_id: AssetId,
) -> Result<AssetMetadata, GlbMetadataError> {
    let metadata = AssetMetadata::new(fresh_id, AssetImport::StaticGlb)?;
    let bytes = metadata.to_ron()?;
    match mount.write_new_atomic(sidecar, bytes.as_bytes()) {
        Ok(()) => Ok(metadata),
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            read_metadata(mount, sidecar)
        }
        Err(source) => Err(GlbMetadataError::Write {
            path: sidecar.into(),
            source,
        }),
    }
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
    /// The source could not be loaded as static geometry.
    #[error(transparent)]
    Source(#[from] GlbLoadError),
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
    /// The metadata for first assignment could not be constructed or encoded.
    #[error(transparent)]
    New(#[from] AssetMetadataError),
    /// A newly assigned sidecar could not be published.
    #[error("could not publish asset metadata '{path}': {source}")]
    Write {
        /// Virtual path of the sidecar.
        path: String,
        /// Underlying mount or I/O failure.
        source: io::Error,
    },
}
