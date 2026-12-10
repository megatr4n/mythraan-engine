use mythraan_core::asset_id::AssetId;
use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const FORMAT_VERSION: u32 = 1;

/// Import settings recorded next to the source asset.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum AssetImport {
    /// Imports the selected GLB scene as static geometry.
    StaticGlb,
    /// Imports a static glTF scene with opaque base color materials.
    StaticGltf,
}

/// Stable identity and import settings for one source asset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AssetMetadata {
    asset_id: AssetId,
    import: AssetImport,
}

impl AssetMetadata {
    /// Creates metadata with a fresh, project-unique identifier supplied by the caller.
    ///
    /// # Errors
    /// Returns an error if the identifier is nil.
    pub fn new(asset_id: AssetId, import: AssetImport) -> Result<Self, AssetMetadataError> {
        if *asset_id.as_bytes() == [0; 16] {
            return Err(AssetMetadataError::NilId);
        }
        Ok(Self { asset_id, import })
    }

    /// Returns the identity stored in persistent asset references.
    #[must_use]
    pub const fn asset_id(&self) -> AssetId {
        self.asset_id
    }

    /// Returns the settings used to interpret the source.
    #[must_use]
    pub const fn import(&self) -> AssetImport {
        self.import
    }

    /// Decodes UTF-8 RON from an asset sidecar.
    ///
    /// # Errors
    /// Returns an error for invalid metadata or an unsupported format version.
    pub fn from_ron(bytes: &[u8]) -> Result<Self, AssetMetadataError> {
        let file: MetadataFile = ron::de::from_bytes(bytes).or_else(|source| {
            // A future version may replace fields in the version 1 document.
            if let Ok(header) = ron::de::from_bytes::<MetadataHeader>(bytes) {
                require_current_version(header.format_version)?;
            }
            Err(AssetMetadataError::Parse(Box::new(source)))
        })?;
        require_current_version(file.format_version)?;
        Self::new(file.asset_id, file.import)
    }

    /// Encodes the current format with LF line endings and a final newline.
    ///
    /// # Errors
    /// Returns an error if RON serialization fails.
    pub fn to_ron(&self) -> Result<String, AssetMetadataError> {
        let file = MetadataFile {
            format_version: FORMAT_VERSION,
            asset_id: self.asset_id,
            import: self.import,
        };
        let mut text = ron::ser::to_string_pretty(&file, PrettyConfig::new().new_line("\n"))?;
        text.push('\n');
        Ok(text)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MetadataFile {
    format_version: u32,
    asset_id: AssetId,
    import: AssetImport,
}

#[derive(Deserialize)]
struct MetadataHeader {
    format_version: u32,
}

fn require_current_version(version: u32) -> Result<(), AssetMetadataError> {
    if version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(AssetMetadataError::UnsupportedVersion(version))
    }
}

/// A failure to validate, decode, or encode asset metadata.
#[derive(Debug, Error)]
pub enum AssetMetadataError {
    /// The metadata has no usable identity.
    #[error("asset ID must not be nil")]
    NilId,
    /// This importer cannot interpret the declared format.
    #[error("unsupported asset metadata version {0}")]
    UnsupportedVersion(u32),
    /// The sidecar is malformed.
    #[error("invalid asset metadata RON: {0}")]
    Parse(#[source] Box<ron::error::SpannedError>),
    /// The metadata could not be encoded.
    #[error("could not encode asset metadata RON: {0}")]
    Encode(#[from] ron::Error),
}
