#![forbid(unsafe_code)]

//! Import of source assets into engine-owned CPU data.

mod glb;
mod metadata;
mod metadata_source;
mod source;
mod texture;

pub use glb::{
    BaseColorTexture, GlbError, GltfLoadError, GltfMaterialError, StaticMaterialModel,
    StaticMaterialPart, StaticMesh, StaticModel, StaticPart, StaticVertex, TextureFilter,
    TextureSampler, TextureWrap, decode_static_glb, decode_static_model_glb,
    load_static_material_model_gltf, load_static_model_gltf,
};
pub use metadata::{AssetImport, AssetMetadata, AssetMetadataError};
pub use metadata_source::{
    GlbCatalogError, GlbMetadataError, ImportedGlb, import_glb_asset, load_glb_metadata,
    locate_glb_assets,
};
pub use source::{GlbLoadError, load_static_glb, load_static_model_glb};
pub use texture::{
    DecodedTexture, TextureDecodeError, TextureLoadError, TextureRole, decode_texture, load_texture,
};
