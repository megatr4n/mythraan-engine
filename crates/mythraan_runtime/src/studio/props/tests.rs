use super::*;
use crate::{StudioPropSnapshot, StudioSceneRequest, StudioSceneResponse, studio_outliner};
use mythraan_assets::load_glb_metadata;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const MODEL: &str = "cantilever.glb";
const FIXTURE: &[u8] = include_bytes!("../../../examples/walkthrough/data/cantilever.glb");

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mythraan-test-import-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join(MODEL), FIXTURE).unwrap();
        Self(path)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn runtime_import_uses_one_mesh_for_all_parts_and_keeps_its_id_on_restore() {
    let project = Project::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let (mut world, mut catalog, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let before = studio_outliner(&world);
    let object = props
        .import_glb(&mut world, &mount, MODEL, |mesh| {
            assert_eq!(mesh.indices.len(), 5 * 36 * 2);
            assert_eq!(mesh.vertices.len(), 5 * 24 * 32);
            let source = mythraan_assets::decode_static_model_glb(FIXTURE).unwrap();
            let expected = 24 + u16::try_from(source.parts[1].geometry.indices[0]).unwrap();
            assert_eq!(&mesh.indices[36 * 2..36 * 2 + 2], &expected.to_le_bytes());
            Ok(catalog.insert_mesh(mesh))
        })
        .unwrap();
    let id = load_glb_metadata(&mount, MODEL).unwrap().asset_id();
    assert_eq!(world.get::<ImportedStudioMesh>(object).unwrap().id, id);
    assert_eq!(studio_outliner(&world).len(), before.len() + 1);
    let mut outliner = studio_outliner(&world);
    let StudioSceneResponse::Snapshot(saved) = props
        .document_request(&mut world, &mut outliner, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a scene snapshot");
    };
    assert_eq!(saved.format_version(), 1);
    assert_eq!(saved.objects().last().unwrap().mesh, id);
    assert_eq!(saved.objects().first().unwrap().mesh, STUDIO_CUBE_MESH_ID);

    let mut placement = StudioPropSnapshot::capture(&world, object).unwrap();
    assert!(placement.remove(&mut world));
    assert_eq!(studio_outliner(&world), before);
    assert!(matches!(
        props.document_request(&mut world, &mut outliner, StudioSceneRequest::Snapshot),
        Ok(StudioSceneResponse::Snapshot(_))
    ));
    let restored = placement.restore(&mut world).unwrap();
    assert_ne!(object, restored);
    assert_eq!(world.get::<ImportedStudioMesh>(restored).unwrap().id, id);
    assert!(
        catalog
            .mesh(world.get::<MeshRef>(restored).unwrap())
            .is_some()
    );
    let duplicate = props
        .import_glb(&mut world, &mount, MODEL, |_| {
            panic!("cached mesh was uploaded twice")
        })
        .unwrap();
    assert_ne!(duplicate, restored);
    assert_eq!(world.get::<ImportedStudioMesh>(duplicate).unwrap().id, id);
}

#[test]
fn runtime_import_failure_does_not_change_the_live_objects_or_consume_a_placement_id() {
    let project = Project::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let (mut world, mut catalog, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let before = studio_outliner(&world);
    let first_id = props.next_id;
    fs::write(project.0.join("invalid.glb"), b"not a GLB").unwrap();
    for path in ["missing.glb", "invalid.glb", "../cantilever.glb"] {
        assert!(
            props
                .import_glb(&mut world, &mount, path, |_| panic!(
                    "invalid source reached the renderer"
                ))
                .is_err()
        );
    }
    assert!(
        props
            .import_glb(&mut world, &mount, MODEL, |_| Err(
                GpuError::InvalidDescriptor("injected upload failure")
            ))
            .is_err()
    );
    assert_eq!(studio_outliner(&world), before);
    assert_eq!(props.next_id, first_id);
    assert!(props.imported.is_empty());
    assert!(!project.0.join("invalid.glb.meta").exists());
    let object = props
        .import_glb(&mut world, &mount, MODEL, |mesh| {
            Ok(catalog.insert_mesh(mesh))
        })
        .unwrap();
    assert_eq!(world.get::<StudioId>(object).unwrap().local, first_id);
}
