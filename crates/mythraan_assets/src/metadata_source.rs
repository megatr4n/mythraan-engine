use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    io,
    path::Path,
};

use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use thiserror::Error;

use crate::{
    AssetImport, AssetMetadata, AssetMetadataError, GlbLoadError, GltfMaterialError,
    StaticMaterialModel, StaticModel, StaticPbrModel, load_static_material_model_gltf,
    load_static_model_glb, load_static_pbr_model_gltf,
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
    locate_assets(mount, wanted, Some(AssetImport::StaticGlb))
}

/// Resolves requested static model IDs across GLB and glTF sources in the mount.
/// Missing IDs are omitted. Callers validate the source when loading it.
///
/// # Errors
/// Returns an error if listing fails or a requested ID has duplicate or
/// mismatched metadata.
pub fn locate_model_assets(
    mount: &DirVfs,
    wanted: &BTreeSet<AssetId>,
) -> Result<BTreeMap<AssetId, String>, GlbCatalogError> {
    locate_assets(mount, wanted, None)
}

fn locate_assets(
    mount: &DirVfs,
    wanted: &BTreeSet<AssetId>,
    only: Option<AssetImport>,
) -> Result<BTreeMap<AssetId, String>, GlbCatalogError> {
    let mut assets = BTreeMap::new();
    if wanted.is_empty() {
        return Ok(assets);
    }
    for sidecar in mount.files_with_suffix(".meta", &[".git", ".planning", ".agents", ".codex"])? {
        let Some(path) = sidecar.strip_suffix(".meta") else {
            continue;
        };
        let Some(kind) = source_kind(path) else {
            continue;
        };
        if only.is_some_and(|only| only != kind) {
            continue;
        }
        let Ok(metadata) = read_metadata(mount, &sidecar) else {
            continue;
        };
        let id = metadata.asset_id();
        if !wanted.contains(&id) {
            continue;
        }
        if metadata.import() != kind {
            return Err(GlbCatalogError::ImportKind {
                path: path.to_owned(),
                id,
            });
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

/// A model asset lookup could not produce an unambiguous source path.
#[derive(Debug, Error)]
pub enum GlbCatalogError {
    /// The project directory could not be listed.
    #[error("could not list the project's asset metadata: {0}")]
    List(#[from] io::Error),
    /// A sidecar's import kind disagrees with the source extension.
    #[error("model asset {id} has an incompatible import kind in '{path}.meta'")]
    ImportKind {
        /// Virtual source path.
        path: String,
        /// Requested asset ID.
        id: AssetId,
    },
    /// Two sidecars claim the same requested ID.
    #[error("model asset {id} is ambiguous: '{first}' and '{second}'")]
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
    checked_metadata(
        mount,
        &metadata_path(path, AssetImport::StaticGlb)?,
        AssetImport::StaticGlb,
    )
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
    let sidecar = metadata_path(path, AssetImport::StaticGlb)?;
    let model = load_static_model_glb(mount, path)?;
    let metadata = read_or_assign_metadata(mount, &sidecar, AssetImport::StaticGlb, fresh_id)?;
    Ok(ImportedGlb { model, metadata })
}

/// Validated static glTF geometry and materials with their persistent identity.
#[derive(Debug)]
pub struct ImportedGltf {
    /// All textured parts in the selected glTF scene.
    pub model: StaticMaterialModel,
    /// Metadata loaded from or assigned to the source's sidecar.
    pub metadata: AssetMetadata,
}

/// Reads the mounted `.gltf.meta` sidecar without opening the model source.
///
/// # Errors
/// Returns an error for an invalid path or missing, malformed, or incompatible metadata.
pub fn load_gltf_metadata(mount: &DirVfs, path: &str) -> Result<AssetMetadata, GlbMetadataError> {
    checked_metadata(
        mount,
        &metadata_path(path, AssetImport::StaticGltf)?,
        AssetImport::StaticGltf,
    )
}

/// Validates a mounted glTF and assigns a new identity only if its sidecar is missing.
///
/// # Errors
/// Returns an error for invalid source data or if compatible metadata cannot be read or created.
pub fn import_gltf_asset(
    mount: &DirVfs,
    path: &str,
    fresh_id: AssetId,
) -> Result<ImportedGltf, GltfImportError> {
    let (model, metadata) = import_gltf(mount, path, fresh_id, load_static_material_model_gltf)?;
    Ok(ImportedGltf { model, metadata })
}

/// Validates all opaque PBR material data before assigning a stable glTF ID.
///
/// Applies the same sidecar format and identity policy as `import_gltf_asset`.
///
/// # Errors
/// Returns the material or metadata error. A failed source import leaves the sidecar untouched.
pub fn import_pbr_gltf_asset(
    mount: &DirVfs,
    path: &str,
    fresh_id: AssetId,
) -> Result<(StaticPbrModel, AssetMetadata), GltfImportError> {
    import_gltf(mount, path, fresh_id, load_static_pbr_model_gltf)
}

fn import_gltf<T>(
    mount: &DirVfs,
    path: &str,
    fresh_id: AssetId,
    load: impl FnOnce(&DirVfs, &str) -> Result<T, GltfMaterialError>,
) -> Result<(T, AssetMetadata), GltfImportError> {
    let sidecar = metadata_path(path, AssetImport::StaticGltf)?;
    let model = load(mount, path)?;
    let metadata = read_or_assign_metadata(mount, &sidecar, AssetImport::StaticGltf, fresh_id)?;
    Ok((model, metadata))
}

/// A static glTF could not be validated or assigned a compatible identity.
#[derive(Debug, Error)]
pub enum GltfImportError {
    /// The model or its dependencies could not be decoded.
    #[error(transparent)]
    Source(#[from] GltfMaterialError),
    /// The sidecar was absent, invalid, or could not be created.
    #[error(transparent)]
    Metadata(#[from] GlbMetadataError),
}

fn read_or_assign_metadata(
    mount: &DirVfs,
    sidecar: &str,
    kind: AssetImport,
    fresh_id: AssetId,
) -> Result<AssetMetadata, GlbMetadataError> {
    match checked_metadata(mount, sidecar, kind) {
        Err(GlbMetadataError::Read { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            assign_metadata(mount, sidecar, kind, fresh_id)
        }
        result => result,
    }
}

fn assign_metadata(
    mount: &DirVfs,
    sidecar: &str,
    kind: AssetImport,
    fresh_id: AssetId,
) -> Result<AssetMetadata, GlbMetadataError> {
    let metadata = AssetMetadata::new(fresh_id, kind)?;
    let bytes = metadata.to_ron()?;
    match mount.write_new_atomic(sidecar, bytes.as_bytes()) {
        Ok(()) => Ok(metadata),
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            checked_metadata(mount, sidecar, kind)
        }
        Err(source) => Err(GlbMetadataError::Write {
            path: sidecar.into(),
            source,
        }),
    }
}

fn source_kind(path: &str) -> Option<AssetImport> {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    let extension = Path::new(name).extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("glb") {
        Some(AssetImport::StaticGlb)
    } else if extension.eq_ignore_ascii_case("gltf") {
        Some(AssetImport::StaticGltf)
    } else {
        None
    }
}

fn metadata_path(path: &str, kind: AssetImport) -> Result<String, GlbMetadataError> {
    if source_kind(path) != Some(kind) {
        return Err(match kind {
            AssetImport::StaticGlb => GlbMetadataError::NotGlb(path.into()),
            AssetImport::StaticGltf => GlbMetadataError::NotGltf(path.into()),
        });
    }
    Ok(format!("{path}.meta"))
}

fn checked_metadata(
    mount: &DirVfs,
    path: &str,
    kind: AssetImport,
) -> Result<AssetMetadata, GlbMetadataError> {
    let metadata = read_metadata(mount, path)?;
    if metadata.import() != kind {
        return Err(GlbMetadataError::ImportKind(path.into()));
    }
    Ok(metadata)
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

/// A model asset sidecar could not be loaded or assigned.
#[derive(Debug, Error)]
pub enum GlbMetadataError {
    /// The requested source name has no GLB extension.
    #[error("expected a GLB source path, got '{0}'")]
    NotGlb(String),
    /// The requested source name has no glTF extension.
    #[error("expected a glTF source path, got '{0}'")]
    NotGltf(String),
    /// The stored import kind does not agree with the requested source format.
    #[error("asset metadata '{0}' has an incompatible import kind")]
    ImportKind(String),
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
