#![forbid(unsafe_code)]

//! Import of source assets into engine-owned CPU data.

mod glb;
mod metadata;
mod source;

pub use glb::{
    GlbError, StaticMesh, StaticModel, StaticPart, StaticVertex, decode_static_glb,
    decode_static_model_glb,
};
pub use metadata::{AssetImport, AssetMetadata, AssetMetadataError};
pub use source::{GlbLoadError, load_static_glb, load_static_model_glb};
