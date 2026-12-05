//! Scene source file operations on a directory mount, without a GPU or world.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use mythraan_core::vfs::DirVfs;
use mythraan_reflect::ReflectFields;
use mythraan_scene::{SceneCodecError, SceneDocument, SceneFileError, SceneValidationError};

const STUDIO_V1: &[u8] = include_bytes!("data/studio-v1.scene.ron");
const PATH: &str = "main.scene.ron";
const LIMIT: usize = 8 * 1024 * 1024;

struct SceneDirectory(PathBuf);

impl SceneDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let parent = std::env::temp_dir();
        loop {
            let path = parent.join(format!(
                "mythraan-scene-files-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("could not create a scene test directory: {error}"),
            }
        }
    }

    fn mount(&self) -> DirVfs {
        DirVfs::new(&self.0).unwrap()
    }
}

impl Drop for SceneDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn opens_and_saves_canonical_scene_bytes_under_the_mount() {
    let directory = SceneDirectory::new();
    fs::create_dir(directory.0.join("scenes")).unwrap();
    fs::write(directory.0.join(PATH), STUDIO_V1).unwrap();

    let mount = directory.mount();
    let saved = "scenes/copy.scene.ron";
    let document = SceneDocument::load(&mount, PATH).unwrap();
    document.save(&mount, saved).unwrap();

    assert_eq!(fs::read(directory.0.join(saved)).unwrap(), STUDIO_V1);
    assert_eq!(
        SceneDocument::load(&directory.mount(), saved).unwrap(),
        document
    );
}

#[test]
fn invalid_document_does_not_replace_the_saved_scene() {
    let directory = SceneDirectory::new();
    let mount = directory.mount();
    fs::write(directory.0.join(PATH), STUDIO_V1).unwrap();
    let mut document = SceneDocument::load(&mount, PATH).unwrap();
    *document
        .field_mut("next_local_id")
        .unwrap()
        .downcast_mut::<u64>()
        .unwrap() = 0;

    assert!(matches!(
        document.save(&mount, PATH),
        Err(SceneFileError::Encode {
            path,
            source: SceneCodecError::Invalid(SceneValidationError::ZeroNextId),
        }) if path == PATH
    ));
    assert_eq!(fs::read(directory.0.join(PATH)).unwrap(), STUDIO_V1);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn reports_the_requested_path_and_parse_position_for_a_broken_scene() {
    let directory = SceneDirectory::new();
    fs::write(directory.0.join(PATH), b"(format_version: 1,\n&").unwrap();

    assert!(matches!(
        SceneDocument::load(&directory.mount(), PATH),
        Err(SceneFileError::Decode {
            path,
            source: SceneCodecError::Parse(error),
        }) if path == PATH && error.span.start.line == 2
    ));
}

#[test]
fn rejects_an_unsupported_suffix_and_parent_traversal() {
    let directory = SceneDirectory::new();
    let mount = directory.mount();
    let document = SceneDocument::new(1, vec![]).unwrap();
    let wrong_suffix = "main.ron";
    let outside = "../main.scene.ron";

    assert!(matches!(
        SceneDocument::load(&mount, wrong_suffix),
        Err(SceneFileError::InvalidExtension(path)) if path == wrong_suffix
    ));
    assert!(matches!(
        document.save(&mount, wrong_suffix),
        Err(SceneFileError::InvalidExtension(path)) if path == wrong_suffix
    ));
    assert!(matches!(
        SceneDocument::load(&mount, outside),
        Err(SceneFileError::Read { path, source })
            if path == outside && source.kind() == io::ErrorKind::InvalidInput
    ));
    assert!(matches!(
        document.save(&mount, outside),
        Err(SceneFileError::Write { path, source })
            if path == outside && source.kind() == io::ErrorKind::InvalidInput
    ));
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
}

#[test]
fn applies_the_same_file_limit_to_load_and_save() {
    let directory = SceneDirectory::new();
    let mount = directory.mount();
    let destination = directory.0.join(PATH);
    fs::File::create(&destination)
        .unwrap()
        .set_len(LIMIT as u64 + 1)
        .unwrap();
    assert!(matches!(
        SceneDocument::load(&mount, PATH),
        Err(SceneFileError::TooLarge(path)) if path == PATH
    ));

    fs::write(&destination, STUDIO_V1).unwrap();
    let document = SceneDocument::load(&mount, PATH).unwrap();
    let mut objects = document.objects().to_vec();
    objects[0].name = "x".repeat(LIMIT);
    let large = SceneDocument::new(document.next_local_id(), objects).unwrap();
    assert!(matches!(
        large.save(&mount, PATH),
        Err(SceneFileError::TooLarge(path)) if path == PATH
    ));
    assert_eq!(fs::read(destination).unwrap(), STUDIO_V1);
}
