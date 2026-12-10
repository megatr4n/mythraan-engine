use std::{collections::BTreeSet, fs};

use mythraan_assets::{
    AssetImport, AssetMetadata, import_gltf_asset, load_gltf_metadata, locate_model_assets,
};
use mythraan_core::{asset_id::AssetId, vfs::DirVfs};

use super::{MODEL, external_fixture};

#[test]
fn gltf_identity_survives_repeat_import_and_a_manifest_rename() {
    let (project, _) = external_fixture();
    let mount = DirVfs::new(&project.0).unwrap();
    let first_id = AssetId::from_bytes([71; 16]);
    let first = import_gltf_asset(&mount, MODEL, first_id).unwrap();
    let again = import_gltf_asset(&mount, MODEL, AssetId::from_bytes([72; 16])).unwrap();
    assert_eq!(first.metadata, again.metadata);
    assert_eq!(first.metadata.asset_id(), first_id);
    assert_eq!(first.metadata.import(), AssetImport::StaticGltf);
    assert_eq!(first.model.parts, again.model.parts);

    let renamed = "models/new-name.GLTF";
    for suffix in ["", ".meta"] {
        fs::rename(
            project.0.join(format!("{MODEL}{suffix}")),
            project.0.join(format!("{renamed}{suffix}")),
        )
        .unwrap();
    }
    assert_eq!(load_gltf_metadata(&mount, renamed).unwrap(), first.metadata);
    assert_eq!(
        locate_model_assets(&mount, &BTreeSet::from([first_id]))
            .unwrap()
            .get(&first_id),
        Some(&renamed.to_owned())
    );
    assert_eq!(
        import_gltf_asset(&mount, renamed, AssetId::from_bytes([72; 16]))
            .unwrap()
            .model
            .parts,
        first.model.parts
    );

    fs::write(
        project.0.join("collision.glb.meta"),
        AssetMetadata::new(first_id, AssetImport::StaticGlb)
            .unwrap()
            .to_ron()
            .unwrap(),
    )
    .unwrap();
    let error = locate_model_assets(&mount, &BTreeSet::from([first_id]))
        .unwrap_err()
        .to_string();
    assert!(error.contains("collision.glb") && error.contains(renamed));
}

#[test]
fn gltf_identity_preserves_invalid_metadata_and_leaves_a_failed_decode_unidentified() {
    let (project, _) = external_fixture();
    let mount = DirVfs::new(&project.0).unwrap();
    let id = AssetId::from_bytes([73; 16]);
    let sidecar = project.0.join(format!("{MODEL}.meta"));
    let good = fs::read(project.0.join(MODEL)).unwrap();
    fs::write(project.0.join(MODEL), b"not glTF").unwrap();
    assert!(import_gltf_asset(&mount, MODEL, id).is_err());
    assert!(!sidecar.exists());
    fs::write(project.0.join(MODEL), good).unwrap();
    let wrong = AssetMetadata::new(id, AssetImport::StaticGlb)
        .unwrap()
        .to_ron()
        .unwrap();
    for bytes in [b"not RON".as_slice(), wrong.as_bytes()] {
        fs::write(&sidecar, bytes).unwrap();
        assert!(import_gltf_asset(&mount, MODEL, id).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), bytes);
    }
}
