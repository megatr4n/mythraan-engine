//! CPU tests for the versioned asset sidecar format.

use mythraan_assets::{AssetImport, AssetMetadata};

#[test]
fn round_trips_an_asset_id_and_import_settings() {
    let id = "550e8400-e29b-41d4-a716-446655440000".parse().unwrap();
    let metadata = AssetMetadata::new(id, AssetImport::StaticGlb).unwrap();
    let decoded = AssetMetadata::from_ron(metadata.to_ron().unwrap().as_bytes()).unwrap();
    assert_eq!(decoded.asset_id(), id);
    assert_eq!(decoded.import(), AssetImport::StaticGlb);
}
