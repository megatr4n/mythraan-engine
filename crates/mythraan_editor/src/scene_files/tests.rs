use super::*;

#[test]
fn sphere_demo_disables_save_and_save_as_and_allows_closing() {
    let mut files = SceneFiles {
        demo_only: true,
        path: Some("project.scene.ron".into()),
        ..Default::default()
    };
    files.save(None);
    assert!(files.take_request(true).is_none());
    files.ask_path(Dialog::Save(None));
    assert!(!files.busy());
    files.handle_close(true);
    assert!(files.close);
}

#[test]
fn textured_import_queues_only_the_relative_path_and_mount() {
    let mount = Arc::new(DirVfs::new(".").unwrap());
    let mut files = SceneFiles {
        mount: Some(Arc::clone(&mount)),
        ..SceneFiles::default()
    };
    files.ask_path(Dialog::ImportTextured);
    files.filename = "  models/sample.gltf  ".to_owned();
    decide(&mut files, Choice::Confirm, false);
    let (selected_mount, path) = files.textured_import.take().unwrap();
    assert!(Arc::ptr_eq(&selected_mount, &mount));
    assert_eq!(path, "models/sample.gltf");
    assert!(files.import.is_none());
    assert!(!files.busy());
}

fn decide(files: &mut SceneFiles, choice: Choice, dirty: bool) {
    let dialog = files.dialog.take().expect("file dialog");
    files.choose(dialog, choice, dirty);
}

#[test]
fn project_asset_open_failure_releases_the_request_and_keeps_the_current_save_path() {
    let mut files = SceneFiles {
        path: Some("active.scene.ron".to_owned()),
        pending: Some((None, Operation::Open("other.scene.ron".to_owned()))),
        ..Default::default()
    };
    files.asset_open_failed("could not locate a GLB");
    assert!(files.pending.is_none());
    assert!(matches!(
        &files.dialog,
        Some(Dialog::Error(message)) if message == "other.scene.ron: could not locate a GLB"
    ));
    decide(&mut files, Choice::Cancel, true);
    files.save(None);
    assert!(matches!(
        &files.pending,
        Some((Some(StudioSceneRequest::Snapshot), Operation::Save(path, None)))
            if path == "active.scene.ron"
    ));
}

#[test]
fn glb_dialog_queues_a_relative_path_on_the_same_mount_without_leaving_the_scene() {
    let mount = Arc::new(DirVfs::new(".").unwrap());
    let mut files = SceneFiles {
        mount: Some(Arc::clone(&mount)),
        path: Some("active.scene.ron".to_owned()),
        ..Default::default()
    };
    files.ask_path(Dialog::ImportGlb);
    assert!(files.filename.is_empty());
    files.filename = "  models/asset.GLB  ".to_owned();
    decide(&mut files, Choice::Confirm, true);
    assert!(files.busy());
    let (queued, path) = files.import.take().unwrap();
    assert!(Arc::ptr_eq(&queued, &mount));
    assert_eq!(path, "models/asset.GLB");
    assert_eq!(files.path.as_deref(), Some("active.scene.ron"));
    assert!(files.take_request(true).is_none());
    assert!(!files.busy());
}

#[test]
fn decision_cancel_then_discard_dirty_close() {
    let mut files = SceneFiles::default();
    files.handle_close(true);
    assert!(matches!(files.dialog, Some(Dialog::Unsaved(Leave::Close))));
    assert!(!files.close);
    decide(&mut files, Choice::Cancel, true);
    assert!(!files.close);
    assert!(!files.busy());

    files.handle_close(true);
    decide(&mut files, Choice::Discard, true);
    assert!(files.close);
    assert!(files.take_request(true).is_none());
}

#[test]
fn decision_save_to_a_new_path_preserves_the_close_intent() {
    let mut files = SceneFiles::default();
    files.handle_close(true);
    decide(&mut files, Choice::Save, true);
    assert!(matches!(
        files.dialog,
        Some(Dialog::Save(Some(Leave::Close)))
    ));
    files.filename = "new.scene.ron".to_owned();
    decide(&mut files, Choice::Confirm, true);
    assert!(matches!(
        files.take_request(true),
        Some(StudioSceneRequest::Snapshot)
    ));
    assert!(
        matches!(files.pending, Some((None, Operation::Save(path, Some(Leave::Close)))) if path == "new.scene.ron")
    );
    assert!(!files.close);
}

#[test]
fn decision_unsaved_open_cancel_keeps_the_current_document() {
    let mut files = SceneFiles {
        path: Some("active.scene.ron".to_owned()),
        ..Default::default()
    };
    files.ask_path(Dialog::Open);
    files.filename = "other.scene.ron".to_owned();
    decide(&mut files, Choice::Confirm, true);
    assert!(
        matches!(&files.dialog, Some(Dialog::Unsaved(Leave::Open(path))) if path == "other.scene.ron")
    );
    decide(&mut files, Choice::Cancel, true);
    assert_eq!(files.path.as_deref(), Some("active.scene.ron"));
    assert!(files.take_request(true).is_none());
}

#[test]
fn decision_failed_save_stops_a_confirmed_close() {
    let mut files = SceneFiles {
        path: Some("active.scene.ron".to_owned()),
        ..Default::default()
    };
    files.handle_close(true);
    decide(&mut files, Choice::Save, true);
    assert!(matches!(
        files.take_request(true),
        Some(StudioSceneRequest::Snapshot)
    ));
    let snapshot = SceneDocument::new(1, vec![]).unwrap();
    assert!(!files.complete(Ok(StudioSceneResponse::Snapshot(snapshot))));
    assert!(!files.close);
    assert!(matches!(files.dialog, Some(Dialog::Error(_))));
    assert_eq!(files.path.as_deref(), Some("active.scene.ron"));
}

#[test]
fn decision_rejected_world_replacement_keeps_the_old_path_and_dirty_status() {
    let mut files = SceneFiles {
        path: Some("active.scene.ron".to_owned()),
        pending: Some((None, Operation::Open("other.scene.ron".to_owned()))),
        ..Default::default()
    };
    assert!(!files.complete(Err(StudioSceneError::Hierarchy(1))));
    assert!(matches!(files.dialog, Some(Dialog::Error(_))));
    assert_eq!(files.path.as_deref(), Some("active.scene.ron"));
}

#[test]
fn save_open_and_close_on_a_mounted_directory() {
    use mythraan_math::transform::Transform;
    use mythraan_runtime::{STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID};
    use mythraan_scene::{SceneObject, ScenePhysicsRole};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Output(PathBuf);
    impl Drop for Output {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let output = loop {
        let suffix = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mythraan-files-{}-{suffix}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => break Output(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("could not create test directory: {error}"),
        }
    };
    let mut files = SceneFiles {
        mount: Some(Arc::new(DirVfs::new(&output.0).unwrap())),
        ..Default::default()
    };
    let dirty = true;
    let doc = SceneDocument::new(71, vec![]).unwrap();
    let other = SceneDocument::new(83, vec![]).unwrap();
    other
        .save(files.mount.as_ref().unwrap(), "other.scene.ron")
        .unwrap();

    files.save(None);
    files.filename = "studio.scene.ron".to_owned();
    decide(&mut files, Choice::Confirm, dirty);
    assert!(matches!(
        files.take_request(true),
        Some(StudioSceneRequest::Snapshot)
    ));
    assert!(files.complete(Ok(StudioSceneResponse::Snapshot(doc.clone()))));
    assert_eq!(files.path.as_deref(), Some("studio.scene.ron"));

    let edited = SceneDocument::new(
        72,
        vec![SceneObject {
            id: 21,
            name: "Saved platform".into(),
            transform: Transform::IDENTITY.into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        }],
    )
    .unwrap()
    .with_physics_roles([(21, ScenePhysicsRole::Static)])
    .unwrap();
    files.leave(Leave::Open("other.scene.ron".to_owned()), dirty);
    decide(&mut files, Choice::Save, dirty);
    assert!(matches!(
        files.take_request(true),
        Some(StudioSceneRequest::Snapshot)
    ));
    assert!(files.complete(Ok(StudioSceneResponse::Snapshot(edited.clone()))));
    let Some(StudioSceneRequest::Replace(opened)) = files.take_request(true) else {
        panic!("expected open request")
    };
    assert_eq!(opened, other);
    assert_eq!(
        SceneDocument::load(files.mount.as_ref().unwrap(), "studio.scene.ron").unwrap(),
        edited
    );
    assert_eq!(
        fs::read_to_string(output.0.join("studio.scene.ron")).unwrap(),
        edited.to_ron().unwrap()
    );
    assert!(files.complete(Ok(StudioSceneResponse::Replaced)));
    assert_eq!(files.path.as_deref(), Some("other.scene.ron"));

    files.leave(Leave::Open("studio.scene.ron".to_owned()), dirty);
    decide(&mut files, Choice::Discard, dirty);
    let Some(StudioSceneRequest::Replace(reopened)) = files.take_request(true) else {
        panic!("expected open request")
    };
    assert_eq!(reopened, edited);
    assert_eq!(files.path.as_deref(), Some("other.scene.ron"));
    assert!(files.complete(Ok(StudioSceneResponse::Replaced)));

    files.handle_close(dirty);
    decide(&mut files, Choice::Save, dirty);
    assert!(matches!(
        files.take_request(true),
        Some(StudioSceneRequest::Snapshot)
    ));
    assert!(!files.close);
    assert!(files.complete(Ok(StudioSceneResponse::Snapshot(doc))));
    assert!(files.close);
}

#[test]
fn a_preview_defers_snapshots_until_editing_resumes() {
    let mut files = SceneFiles::default();
    files.queue_save("preview.scene.ron".to_owned(), None);
    assert!(files.take_request(false).is_none());
    assert!(files.busy());
    assert!(matches!(
        files.take_request(true),
        Some(StudioSceneRequest::Snapshot)
    ));
}
