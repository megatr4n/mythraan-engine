//! Native filesystem tests for project-scoped texture loading.

use std::{fs, io};

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mythraan_assets::{TextureDecodeError, TextureLoadError, TextureRole, load_texture};
use mythraan_core::vfs::DirVfs;

#[path = "support/directory.rs"]
mod directory;

use directory::TestDirectory;

#[test]
fn loads_texture_by_signature_under_project_mount() {
    let project = TestDirectory::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let path = "images/tile.source";
    let pixels = [43, 70, 123, 130];
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&pixels, 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    fs::create_dir(project.0.join("images")).unwrap();
    fs::write(project.0.join(path), png).unwrap();

    let texture = load_texture(&mount, path, TextureRole::Linear).unwrap();
    assert_eq!(texture.extent(), [1, 1]);
    assert_eq!(texture.role(), TextureRole::Linear);
    assert_eq!(texture.rgba8(), &pixels);
}

#[test]
fn mount_rejects_unscoped_and_oversized_texture_sources() {
    let project = TestDirectory::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let role = TextureRole::Srgb;
    assert!(matches!(
        load_texture(&mount, "../outside.png", role),
        Err(TextureLoadError::Read { path, source })
            if path == "../outside.png" && source.kind() == io::ErrorKind::InvalidInput
    ));

    let path = "large.png";
    fs::File::create(project.0.join(path))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    assert!(matches!(
        load_texture(&mount, path, role),
        Err(TextureLoadError::Read { path: reported, source })
            if reported == path && source.kind() == io::ErrorKind::FileTooLarge
    ));
}

#[test]
fn preserves_virtual_paths_in_texture_errors() {
    let project = TestDirectory::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let role = TextureRole::Srgb;
    let path = "missing.png";
    assert!(matches!(
        load_texture(&mount, path, role),
        Err(TextureLoadError::Read { path: reported, source })
            if reported == path && source.kind() == io::ErrorKind::NotFound
    ));

    let path = "broken.png";
    fs::write(project.0.join(path), b"\x89PNG\r\n\x1a\n").unwrap();
    assert!(matches!(
        load_texture(&mount, path, role),
        Err(TextureLoadError::Decode { path: reported, source: TextureDecodeError::Decode(_) })
            if reported == path
    ));
}
