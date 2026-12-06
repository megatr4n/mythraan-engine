use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir();
        loop {
            let path = base.join(format!(
                "mythraan-vfs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("could not create test directory: {error}"),
            }
        }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn bounded_stream_reads_accept_the_limit_and_probe_only_one_extra_byte() {
    assert_eq!(read_up_to(b"".as_slice(), 0).unwrap(), b"");
    assert_eq!(read_up_to(b"0123".as_slice(), 4).unwrap(), b"0123");

    let mut input = io::Cursor::new(b"0123456789");
    assert_eq!(
        read_up_to(&mut input, 4).unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
    assert_eq!(input.position(), 5);
}

#[test]
fn bounded_directory_read_checks_paths_and_file_size() {
    let root = TestDir::new();
    fs::create_dir(root.0.join("scenes")).unwrap();
    fs::write(root.0.join("scenes/main.ron"), b"0123").unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();

    assert_eq!(vfs.read_bounded("scenes/main.ron", 4).unwrap(), b"0123");
    for (path, expected) in [
        ("scenes/main.ron", io::ErrorKind::FileTooLarge),
        ("scenes/missing.ron", io::ErrorKind::NotFound),
        ("scenes", io::ErrorKind::InvalidInput),
        ("../main.ron", io::ErrorKind::InvalidInput),
        ("/main.ron", io::ErrorKind::InvalidInput),
    ] {
        assert_eq!(vfs.read_bounded(path, 3).unwrap_err().kind(), expected);
    }
}

#[test]
fn prefix_read_keeps_the_same_mount_scope_and_ignores_trailing_bytes() {
    let root = TestDir::new();
    fs::write(root.0.join("buffer.bin"), b"0123trailing").unwrap();
    let mount = DirVfs::new(&root.0).unwrap();
    assert_eq!(mount.read_prefix("buffer.bin", 4).unwrap(), b"0123");
    assert!(mount.read_prefix("buffer.bin", 0).unwrap().is_empty());
    assert_eq!(
        mount
            .read_prefix("buffer.bin", usize::MAX)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert_eq!(
        mount.read_prefix("../buffer.bin", 0).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn lists_matching_files_in_virtual_order_with_exact_directory_exclusions() {
    let root = TestDir::new();
    fs::create_dir_all(root.0.join("models/old")).unwrap();
    fs::create_dir_all(root.0.join("old")).unwrap();
    for path in [
        "z.meta",
        "models/old/part.meta",
        "old/skip.meta",
        "readme.txt",
    ] {
        fs::write(root.0.join(path), []).unwrap();
    }
    let mount = DirVfs::new(&root.0).unwrap();
    assert_eq!(
        mount.files_with_suffix(".meta", &["old"]).unwrap(),
        ["models/old/part.meta", "z.meta"]
    );
}

#[cfg(unix)]
#[test]
fn directory_listing_does_not_follow_file_or_directory_symlinks() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new();
    let outside = TestDir::new();
    fs::write(outside.0.join("private.meta"), []).unwrap();
    symlink(&outside.0, root.0.join("outside")).unwrap();
    symlink(outside.0.join("private.meta"), root.0.join("link.meta")).unwrap();
    symlink(".", root.0.join("loop")).unwrap();
    let mount = DirVfs::new(&root.0).unwrap();
    assert!(mount.files_with_suffix(".meta", &[]).unwrap().is_empty());
}

#[test]
fn atomic_write_creates_and_replaces_a_file() {
    let root = TestDir::new();
    let directory = root.0.join("scenes");
    fs::create_dir(&directory).unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();
    let path = "scenes/main.ron";

    vfs.write_atomic(path, b"original scene").unwrap();
    vfs.write_atomic_with(path, Publish::Replace, |file| {
        file.write_all(b"new")?;
        assert_eq!(vfs.read(path)?, b"original scene");
        Ok(())
    })
    .unwrap();
    assert_eq!(vfs.read(path).unwrap(), b"new");
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn interrupted_atomic_write_keeps_the_old_file_and_removes_the_temporary() {
    let root = TestDir::new();
    let vfs = DirVfs::new(&root.0).unwrap();
    let path = "main.ron";
    vfs.write_atomic(path, b"original").unwrap();

    let error = vfs
        .write_atomic_with(path, Publish::Replace, |file| {
            file.write_all(b"incomplete")?;
            Err(io::Error::other("injected write failure"))
        })
        .unwrap_err();

    assert_eq!(error.to_string(), "injected write failure");
    assert_eq!(vfs.read(path).unwrap(), b"original");
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
}

#[test]
fn overlapping_saves_with_two_mounts_use_distinct_temporary_files() {
    let root = TestDir::new();
    let path = "main.ron";
    fs::write(root.0.join(path), b"original").unwrap();
    let first = DirVfs::new(&root.0).unwrap();
    let second = DirVfs::new(&root.0).unwrap();

    first
        .write_atomic_with(path, Publish::Replace, |file| {
            file.write_all(b"first")?;
            second.write_atomic(path, b"second")?;
            assert_eq!(first.read(path)?, b"second");
            file.write_all(b" complete")
        })
        .unwrap();

    assert_eq!(first.read(path).unwrap(), b"first complete");
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
}

#[test]
fn rename_failure_removes_the_temporary_file() {
    let root = TestDir::new();
    let vfs = DirVfs::new(&root.0).unwrap();
    let path = "main.ron";
    let conflicting_directory = root.0.join(path);
    let result = vfs.write_atomic_with(path, Publish::Replace, |file| {
        file.write_all(b"new scene")?;
        fs::create_dir(&conflicting_directory)
    });

    assert!(result.is_err());
    assert!(conflicting_directory.is_dir());
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
}

#[test]
fn atomic_write_rejects_parent_and_absolute_paths_and_directories() {
    let root = TestDir::new();
    fs::create_dir(root.0.join("directory.ron")).unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();
    for path in ["../main.ron", "/main.ron", "directory.ron"] {
        assert_eq!(
            vfs.write_atomic(path, b"new").unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
}

#[test]
fn atomic_creation_cannot_replace_a_concurrent_winner() {
    let root = TestDir::new();
    let first = DirVfs::new(&root.0).unwrap();
    let second = DirVfs::new(&root.0).unwrap();
    let path = "model.glb.meta";

    let result = first.write_atomic_with(path, Publish::Create, |file| {
        file.write_all(b"first candidate")?;
        assert_eq!(
            first.read(path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        second.write_new_atomic(path, b"winner")
    });

    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(first.read(path).unwrap(), b"winner");
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn atomic_write_cannot_update_files_through_external_links() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new();
    let outside = TestDir::new();
    let target = outside.0.join("original.ron");
    fs::write(&target, b"outside").unwrap();
    symlink(&outside.0, root.0.join("external")).unwrap();
    symlink(&target, root.0.join("alias.ron")).unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();

    assert_eq!(
        vfs.write_atomic("external/original.ron", b"new")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        vfs.write_atomic("alias.ron", b"new").unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(fs::read(&target).unwrap(), b"outside");
    assert_eq!(fs::read_link(root.0.join("alias.ron")).unwrap(), target);
}

#[test]
fn reads_nested_files_and_preserves_not_found() {
    let root = TestDir::new();
    fs::create_dir(root.0.join("settings")).unwrap();
    fs::write(root.0.join("settings/project.ron"), b"()").unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();

    assert_eq!(vfs.read("settings/project.ron").unwrap(), b"()");
    assert_eq!(
        vfs.read("settings/missing.ron").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        vfs.read("settings").unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn loads_engine_config_from_the_directory_backend() {
    use crate::config::ConfigError;
    use crate::prelude::{EngineConfig, QualityPreset};

    let root = TestDir::new();
    let vfs = DirVfs::new(&root.0).unwrap();
    let path = "project.ron";
    let file = root.0.join(path);

    assert_eq!(
        EngineConfig::load(&vfs, path).unwrap().quality(),
        QualityPreset::Medium
    );
    fs::write(&file, b"(format_version: 1, quality: Low)").unwrap();
    assert_eq!(
        EngineConfig::load(&vfs, path).unwrap().quality(),
        QualityPreset::Low
    );
    fs::write(&file, b"(format_version: 1, quality: Broken)").unwrap();
    assert!(matches!(
        EngineConfig::load(&vfs, path),
        Err(ConfigError::Parse { path: invalid, .. }) if invalid == path
    ));
    assert!(matches!(
        EngineConfig::load(&vfs, "../project.ron"),
        Err(ConfigError::Read { source, .. }) if source.kind() == io::ErrorKind::InvalidInput
    ));
}

#[test]
fn rejects_absolute_parent_and_nonportable_paths() {
    let root = TestDir::new();
    let vfs = DirVfs::new(&root.0).unwrap();
    for path in [
        "",
        ".",
        "../project.ron",
        "settings/../project.ron",
        "/project.ron",
        "C:/project.ron",
        "settings\\project.ron",
        "project.ron:stream",
        "settings//project.ron",
        "settings/\0",
    ] {
        assert_eq!(
            vfs.read(path).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "{path:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn rejects_links_that_resolve_outside_the_root() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new();
    let sibling = TestDir::new();
    fs::write(sibling.0.join("external.ron"), b"()").unwrap();
    symlink(&sibling.0, root.0.join("external")).unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();

    assert_eq!(
        vfs.read("external/external.ron").unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        vfs.read_bounded("external/external.ron", 32)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[cfg(unix)]
#[test]
fn follows_relative_links_within_the_root() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new();
    fs::create_dir(root.0.join("settings")).unwrap();
    fs::write(root.0.join("settings/project.ron"), b"()").unwrap();
    symlink("settings/project.ron", root.0.join("project.ron")).unwrap();
    let vfs = DirVfs::new(&root.0).unwrap();

    assert_eq!(vfs.read("project.ron").unwrap(), b"()");
}

#[cfg(unix)]
#[test]
fn stays_bound_to_the_open_root_after_it_is_renamed() {
    let parent = TestDir::new();
    let original = parent.0.join("project");
    fs::create_dir(&original).unwrap();
    fs::write(original.join("asset.bin"), b"original").unwrap();
    let vfs = DirVfs::new(&original).unwrap();

    fs::rename(&original, parent.0.join("renamed")).unwrap();
    fs::create_dir(&original).unwrap();
    fs::write(original.join("asset.bin"), b"replacement").unwrap();

    assert_eq!(vfs.read("asset.bin").unwrap(), b"original");
}
