//! Native filesystem tests for the directory mount.

use std::{
    fs, io,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use mythraan_assets::{GlbError, GlbLoadError, decode_static_glb, load_static_glb};
use mythraan_core::vfs::DirVfs;

const FIXTURE: &[u8] = include_bytes!("data/asymmetric.glb");
const PATH: &str = "model.glb";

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
