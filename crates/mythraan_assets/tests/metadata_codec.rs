//! CPU tests for the versioned asset sidecar format.

use mythraan_assets::{AssetImport, AssetMetadata, AssetMetadataError};
use mythraan_core::asset_id::AssetId;

const V1: &[u8] = b"(
    format_version: 1,
    asset_id: \"550e8400-e29b-41d4-a716-446655440000\",
    import: StaticGlb,
)\n";

#[test]
fn round_trips_an_asset_id_and_import_settings() {
    let id = "550e8400-e29b-41d4-a716-446655440000".parse().unwrap();
    let metadata = AssetMetadata::new(id, AssetImport::StaticGlb).unwrap();
    let decoded = AssetMetadata::from_ron(metadata.to_ron().unwrap().as_bytes()).unwrap();
    assert_eq!(decoded.asset_id(), id);
    assert_eq!(decoded.import(), AssetImport::StaticGlb);
}

#[test]
fn keeps_the_canonical_v1_encoding() {
    let decoded = AssetMetadata::from_ron(V1).unwrap();
    assert_eq!(decoded.to_ron().unwrap().as_bytes(), V1);
}

#[test]
fn reports_unknown_versions_even_when_the_layout_changes() {
    for future in [
        b"(format_version: 2, importer: (kind: Glb))".as_slice(),
        b"(format_version: 2, asset_id: \"550e8400-e29b-41d4-a716-446655440000\", import: StaticGlb)",
    ] {
        assert!(matches!(
            AssetMetadata::from_ron(future),
            Err(AssetMetadataError::UnsupportedVersion(2))
        ));
    }
}

#[test]
fn rejects_incomplete_and_malformed_v1_metadata() {
    for invalid in [
        b"(format_version: 1, import: StaticGlb)".as_slice(),
        b"(format_version: 1, asset_id: \"invalid\", import: StaticGlb)",
        b"(asset_id: \"550e8400-e29b-41d4-a716-446655440000\", import: StaticGlb)",
        b"(format_version: 1, asset_id: \"550e8400-e29b-41d4-a716-446655440000\", import: Other)",
        b"(format_version: 1, asset_id: \"550e8400-e29b-41d4-a716-446655440000\", import: StaticGlb, typo: true)",
    ] {
        assert!(matches!(
            AssetMetadata::from_ron(invalid),
            Err(AssetMetadataError::Parse(_))
        ));
    }
}

#[test]
fn rejects_nil_ids_at_construction_and_decode() {
    let nil = AssetId::from_bytes([0; 16]);
    assert!(matches!(
        AssetMetadata::new(nil, AssetImport::StaticGlb),
        Err(AssetMetadataError::NilId)
    ));
    assert!(matches!(
        AssetMetadata::from_ron(
            b"(format_version: 1, asset_id: \"00000000-0000-0000-0000-000000000000\", import: StaticGlb)"
        ),
        Err(AssetMetadataError::NilId)
    ));
}
