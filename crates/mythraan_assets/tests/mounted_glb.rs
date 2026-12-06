//! Native filesystem tests for the directory mount.

use std::{
    collections::BTreeSet,
    fs, io,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use mythraan_assets::{
    AssetImport, AssetMetadata, AssetMetadataError, GlbCatalogError, GlbError, GlbLoadError,
    GlbMetadataError, decode_static_glb, import_glb_asset, load_glb_metadata, load_static_glb,
    load_static_model_glb, locate_glb_assets,
};
use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use mythraan_math::{aabb::Aabb, glam::Vec3};

#[path = "mounted_glb/gltf.rs"]
mod external_gltf;
mod support;

use support::{FIXTURE, fixture_parts, glb, scene_fixture, with_node};

const PATH: &str = "model.glb";
const SIDECAR: &str = "model.glb.meta";
const ASSET_ID: AssetId = AssetId::from_bytes([1; 16]);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "mythraan-assets-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("could not create a model test directory: {error}"),
            }
        }
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reads_metadata_through_the_mount_without_loading_the_source() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    let expected = AssetMetadata::new(ASSET_ID, AssetImport::StaticGlb).unwrap();
    fs::write(directory.0.join(SIDECAR), expected.to_ron().unwrap()).unwrap();
    assert_eq!(load_glb_metadata(&mount, PATH).unwrap(), expected);
    assert!(matches!(
        load_glb_metadata(&mount, "other.glb"),
        Err(GlbMetadataError::Read { path, source })
            if path == "other.glb.meta" && source.kind() == io::ErrorKind::NotFound
    ));
}

#[test]
fn locates_moved_glb_metadata_and_excludes_private_directories() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    let present = AssetMetadata::new(ASSET_ID, AssetImport::StaticGlb)
        .unwrap()
        .to_ron()
        .unwrap();
    fs::create_dir(directory.0.join("models")).unwrap();
    fs::create_dir(directory.0.join(".planning")).unwrap();
    fs::write(directory.0.join("models/renamed.GLB.meta"), &present).unwrap();
    fs::write(directory.0.join(".planning/ignored.glb.meta"), &present).unwrap();
    fs::write(directory.0.join("broken.glb.meta"), b"bad RON").unwrap();
    fs::write(directory.0.join("image.png.meta"), &present).unwrap();
    let missing = AssetId::from_bytes([2; 16]);
    let paths = locate_glb_assets(&mount, &BTreeSet::from([ASSET_ID, missing])).unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths.get(&ASSET_ID).unwrap(), "models/renamed.GLB");
}

#[test]
fn rejects_ambiguous_requested_ids_in_virtual_path_order() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    let metadata = AssetMetadata::new(ASSET_ID, AssetImport::StaticGlb)
        .unwrap()
        .to_ron()
        .unwrap();
    for path in ["z.glb.meta", "a.glb.meta"] {
        fs::write(directory.0.join(path), &metadata).unwrap();
    }
    let wanted = BTreeSet::from([ASSET_ID]);
    assert!(matches!(
        locate_glb_assets(&mount, &wanted),
        Err(GlbCatalogError::Duplicate { id, first, second })
            if id == ASSET_ID && first == "a.glb" && second == "z.glb"
    ));
    assert!(
        locate_glb_assets(&mount, &BTreeSet::from([AssetId::from_bytes([2; 16])]))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn limits_sidecar_reads_and_rejects_non_glb_and_out_of_mount_paths() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    fs::write(directory.0.join(SIDECAR), [b' '; 4097]).unwrap();
    assert!(matches!(
        load_glb_metadata(&mount, PATH),
        Err(GlbMetadataError::Read { path, source })
            if path == SIDECAR && source.kind() == io::ErrorKind::FileTooLarge
    ));
    for path in ["model.gltf", "model.glb/", "model.glb/."] {
        assert!(matches!(
            load_glb_metadata(&mount, path),
            Err(GlbMetadataError::NotGlb(invalid)) if invalid == path
        ));
    }
    for path in ["../model.glb", "/model.glb"] {
        assert!(matches!(
            load_glb_metadata(&mount, path),
            Err(GlbMetadataError::Read { source, .. })
                if source.kind() == io::ErrorKind::InvalidInput
        ));
    }
}

#[test]
fn assigns_an_id_only_on_first_import() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    fs::write(directory.0.join(PATH), FIXTURE).unwrap();
    let plain_model = load_static_model_glb(&mount, PATH).unwrap();
    assert!(!directory.0.join(SIDECAR).exists());

    let first = import_glb_asset(&mount, PATH, ASSET_ID).unwrap();
    assert_eq!(first.model, plain_model);
    assert_eq!(first.metadata.asset_id(), ASSET_ID);
    assert_eq!(load_glb_metadata(&mount, PATH).unwrap(), first.metadata);
    let sidecar = fs::read(directory.0.join(SIDECAR)).unwrap();

    let reimported = import_glb_asset(&mount, PATH, AssetId::from_bytes([2; 16])).unwrap();
    assert_eq!(reimported.metadata, first.metadata);
    assert_eq!(fs::read(directory.0.join(SIDECAR)).unwrap(), sidecar);
}

#[test]
fn reimport_updates_geometry_without_changing_the_asset_id() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    let source = directory.0.join(PATH);
    fs::write(&source, FIXTURE).unwrap();
    let before = import_glb_asset(&mount, PATH, ASSET_ID).unwrap();
    fs::write(&source, with_node(r#""translation":[2,0,0]"#)).unwrap();
    let after = import_glb_asset(&mount, PATH, AssetId::from_bytes([2; 16])).unwrap();
    assert_ne!(after.model, before.model);
    assert_eq!(after.metadata, before.metadata);
}

#[test]
fn an_invalid_source_cannot_create_a_sidecar() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    assert!(matches!(
        import_glb_asset(&mount, PATH, ASSET_ID),
        Err(GlbMetadataError::Source(GlbLoadError::Read { source, .. }))
            if source.kind() == io::ErrorKind::NotFound
    ));
    fs::write(directory.0.join(PATH), &FIXTURE[..12]).unwrap();
    assert!(matches!(
        import_glb_asset(&mount, PATH, ASSET_ID),
        Err(GlbMetadataError::Source(GlbLoadError::Decode { .. }))
    ));
    assert!(!directory.0.join(SIDECAR).exists());
}

#[test]
fn reimport_preserves_an_existing_invalid_or_future_sidecar() {
    let directory = TestDirectory::new();
    let mount = DirVfs::new(&directory.0).unwrap();
    fs::write(directory.0.join(PATH), FIXTURE).unwrap();
    let sidecar = directory.0.join(SIDECAR);
    let invalid = b"this is not metadata";
    fs::write(&sidecar, invalid).unwrap();
    assert!(matches!(
        import_glb_asset(&mount, PATH, ASSET_ID),
        Err(GlbMetadataError::Decode {
            source: AssetMetadataError::Parse(_),
            ..
        })
    ));
    assert_eq!(fs::read(&sidecar).unwrap(), invalid);

    let future = b"(format_version: 2, data: ())";
    fs::write(&sidecar, future).unwrap();
    assert!(matches!(
        import_glb_asset(&mount, PATH, ASSET_ID),
        Err(GlbMetadataError::Decode {
            source: AssetMetadataError::UnsupportedVersion(2),
            ..
        })
    ));
    assert_eq!(fs::read(&sidecar).unwrap(), future);
}

#[test]
fn concurrent_imports_agree_on_one_persisted_id() {
    use std::{sync::Barrier, thread};

    let directory = TestDirectory::new();
    fs::write(directory.0.join(PATH), FIXTURE).unwrap();
    let gate = Barrier::new(2);
    let other_id = AssetId::from_bytes([2; 16]);
    let (first, second) = thread::scope(|scope| {
        let import = |id| {
            let mount = DirVfs::new(&directory.0).unwrap();
            gate.wait();
            import_glb_asset(&mount, PATH, id).unwrap().metadata
        };
        let first = scope.spawn(move || import(ASSET_ID));
        let second = scope.spawn(move || import(other_id));
        (first.join().unwrap(), second.join().unwrap())
    });
    let mount = DirVfs::new(&directory.0).unwrap();
    assert!([ASSET_ID, other_id].contains(&first.asset_id()));
    assert_eq!(second, first);
    assert_eq!(load_glb_metadata(&mount, PATH).unwrap(), first);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);
}

#[test]
fn keeps_the_id_and_sidecar_bytes_after_moving_and_renaming_the_source() {
    let directory = TestDirectory::new();
    fs::create_dir(directory.0.join("models")).unwrap();
    fs::write(directory.0.join(PATH), FIXTURE).unwrap();
    let mount = DirVfs::new(&directory.0).unwrap();
    let expected = import_glb_asset(&mount, PATH, ASSET_ID).unwrap();
    let bytes = fs::read(directory.0.join(SIDECAR)).unwrap();
    drop(mount);

    let moved = "models/renamed.GLB";
    let moved_sidecar = "models/renamed.GLB.meta";
    fs::rename(directory.0.join(PATH), directory.0.join(moved)).unwrap();
    fs::rename(directory.0.join(SIDECAR), directory.0.join(moved_sidecar)).unwrap();
    let mount = DirVfs::new(&directory.0).unwrap();
    assert!(matches!(
        load_glb_metadata(&mount, PATH),
        Err(GlbMetadataError::Read { source, .. }) if source.kind() == io::ErrorKind::NotFound
    ));
    let distinct_id = AssetId::from_bytes([2; 16]);
    let after = import_glb_asset(&mount, moved, distinct_id).unwrap();
    assert_eq!(after.metadata, expected.metadata);
    assert_eq!(after.model, expected.model);
    assert_eq!(fs::read(directory.0.join(moved_sidecar)).unwrap(), bytes);

    // A source-only copy is a new asset despite its identical contents.
    fs::copy(directory.0.join(moved), directory.0.join(PATH)).unwrap();
    let copy = import_glb_asset(&mount, PATH, distinct_id).unwrap();
    assert_eq!(copy.metadata.asset_id(), distinct_id);
    assert_eq!(copy.model, after.model);
}

#[test]
fn loads_a_model_under_the_mount_and_rejects_parent_traversal() {
    let directory = TestDirectory::new();
    fs::create_dir(directory.0.join("project")).unwrap();
    fs::write(directory.0.join(PATH), FIXTURE).unwrap();
    fs::write(directory.0.join("project").join(PATH), FIXTURE).unwrap();
    let mount = DirVfs::new(directory.0.join("project")).unwrap();
    assert_eq!(
        load_static_glb(&mount, PATH).unwrap(),
        decode_static_glb(FIXTURE).unwrap()
    );
    assert!(matches!(
        load_static_glb(&mount, "../model.glb"),
        Err(GlbLoadError::Read { path, source })
            if path == "../model.glb" && source.kind() == io::ErrorKind::InvalidInput
    ));
}

#[test]
fn reports_size_and_decode_errors_with_the_virtual_path() {
    let directory = TestDirectory::new();
    let file_path = directory.0.join(PATH);
    let file = fs::File::create(&file_path).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    drop(file);
    let mount = DirVfs::new(&directory.0).unwrap();
    assert!(matches!(
        load_static_glb(&mount, PATH),
        Err(GlbLoadError::Read { path, source })
            if path == PATH && source.kind() == io::ErrorKind::FileTooLarge
    ));
    fs::write(file_path, &FIXTURE[..12]).unwrap();
    assert!(matches!(
        load_static_glb(&mount, PATH),
        Err(GlbLoadError::Decode { path, source: GlbError::Container(_) }) if path == PATH
    ));
}

#[test]
fn mounts_a_translated_and_reflected_model() {
    let directory = TestDirectory::new();
    let bytes = with_node(r#""translation":[3,-2,1],"scale":[-2,1,1]"#);
    fs::write(directory.0.join(PATH), bytes).unwrap();
    let mount = DirVfs::new(&directory.0).unwrap();
    let mesh = load_static_glb(&mount, PATH).unwrap();
    assert_eq!(mesh.indices, [0, 2, 1]);
    assert_eq!(mesh.vertices[0].position, [1.0, 0.0, -2.0]);
    assert_eq!(
        mesh.bounds,
        Aabb {
            min: Vec3::new(-7.0, 0.0, -2.0),
            max: Vec3::new(1.0, 1.0, 0.0)
        },
    );
}

#[test]
fn loads_multiple_model_parts_and_reports_errors_with_the_mounted_path() {
    let directory = TestDirectory::new();
    let (_, data) = fixture_parts();
    let scene = scene_fixture(
        r#"{"nodes":[0]}"#,
        r#"{"mesh":0,"children":[1],"translation":[2,0,0]},
           {"mesh":0,"translation":[3,0,0]}"#,
    );
    fs::write(directory.0.join(PATH), glb(&scene, data)).unwrap();
    let mount = DirVfs::new(&directory.0).unwrap();
    let model = load_static_model_glb(&mount, PATH).unwrap();
    assert_eq!(model.parts.len(), 2);
    assert_eq!(
        model.parts[0].geometry.vertices[0].position,
        [3.0, 2.0, -3.0]
    );
    assert_eq!(
        model.parts[1].geometry.vertices[0].position,
        [6.0, 2.0, -3.0]
    );
    assert!(matches!(
        load_static_model_glb(&mount, "../model.glb"),
        Err(GlbLoadError::Read { path, source })
            if path == "../model.glb" && source.kind() == io::ErrorKind::InvalidInput
    ));
    fs::write(directory.0.join(PATH), &FIXTURE[..12]).unwrap();
    assert!(matches!(
        load_static_model_glb(&mount, PATH),
        Err(GlbLoadError::Decode { path, source: GlbError::Container(_) }) if path == PATH
    ));
}
