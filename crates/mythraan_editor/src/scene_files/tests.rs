use super::*;

fn decide(files: &mut SceneFiles, choice: Choice, dirty: bool) {
    let dialog = files.dialog.take().expect("file dialog");
    files.choose(dialog, choice, dirty);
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
    assert!(files.take_request().is_none());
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
        files.take_request(),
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
    assert!(files.take_request().is_none());
}

#[test]
fn decision_failed_save_stops_a_confirmed_close() {
    let mut files = SceneFiles {
        path: Some("active.scene.ron".to_owned()),
        ..Default::default()
    };
    let mut dirty = true;
    files.handle_close(dirty);
    decide(&mut files, Choice::Save, dirty);
    assert!(matches!(
        files.take_request(),
        Some(StudioSceneRequest::Snapshot)
    ));
    let snapshot = SceneDocument::new(1, vec![]).unwrap();
    files.complete(Ok(StudioSceneResponse::Snapshot(snapshot)), &mut dirty);
    assert!(dirty);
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
    let mut dirty = true;
    files.complete(Err(StudioSceneError::Hierarchy(1)), &mut dirty);
    assert!(dirty);
    assert!(matches!(files.dialog, Some(Dialog::Error(_))));
    assert_eq!(files.path.as_deref(), Some("active.scene.ron"));
}

#[test]
fn save_open_and_close_on_a_mounted_directory() {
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
        mount: Some(DirVfs::new(&output.0).unwrap()),
        ..Default::default()
    };
    let mut dirty = true;
    let doc = SceneDocument::new(71, vec![]).unwrap();
    let other = SceneDocument::new(83, vec![]).unwrap();
    other
        .save(files.mount.as_ref().unwrap(), "other.scene.ron")
        .unwrap();

    files.save(None);
    files.filename = "studio.scene.ron".to_owned();
    decide(&mut files, Choice::Confirm, dirty);
    assert!(matches!(
        files.take_request(),
        Some(StudioSceneRequest::Snapshot)
    ));
    files.complete(Ok(StudioSceneResponse::Snapshot(doc.clone())), &mut dirty);
    assert!(!dirty);
    assert_eq!(files.path.as_deref(), Some("studio.scene.ron"));

    dirty = true;
    let edited = SceneDocument::new(72, vec![]).unwrap();
    files.leave(Leave::Open("other.scene.ron".to_owned()), dirty);
    decide(&mut files, Choice::Save, dirty);
    assert!(matches!(
        files.take_request(),
        Some(StudioSceneRequest::Snapshot)
    ));
    files.complete(
        Ok(StudioSceneResponse::Snapshot(edited.clone())),
        &mut dirty,
    );
    assert!(!dirty);
    let Some(StudioSceneRequest::Replace(opened)) = files.take_request() else {
        panic!("expected open request")
    };
    assert_eq!(opened, other);
    assert_eq!(
        SceneDocument::load(files.mount.as_ref().unwrap(), "studio.scene.ron").unwrap(),
        edited
    );
    files.complete(Ok(StudioSceneResponse::Replaced), &mut dirty);
    assert_eq!(files.path.as_deref(), Some("other.scene.ron"));

    dirty = true;
    files.leave(Leave::Open("studio.scene.ron".to_owned()), dirty);
    decide(&mut files, Choice::Discard, dirty);
    let Some(StudioSceneRequest::Replace(reopened)) = files.take_request() else {
        panic!("expected open request")
    };
    assert_eq!(reopened, edited);
    assert!(dirty);
    files.complete(Ok(StudioSceneResponse::Replaced), &mut dirty);
    assert!(!dirty);

    dirty = true;
    files.handle_close(dirty);
    decide(&mut files, Choice::Save, dirty);
    assert!(matches!(
        files.take_request(),
        Some(StudioSceneRequest::Snapshot)
    ));
    assert!(!files.close);
    files.complete(Ok(StudioSceneResponse::Snapshot(doc)), &mut dirty);
    assert!(!dirty);
    assert!(files.close);
}
