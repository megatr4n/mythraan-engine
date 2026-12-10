use super::{FIXTURE, TestDirectory, fixture_parts};
use gltf::json::{self, validation::USize64};
use mythraan_assets::{GltfLoadError, decode_static_model_glb, load_static_model_gltf};
use mythraan_core::vfs::DirVfs;
use std::{fs, io};

#[path = "gltf/identity.rs"]
mod identity;
#[path = "gltf/materials.rs"]
mod materials;

const MODEL: &str = "models/asymmetric.gltf";

fn write_manifest(project: &TestDirectory, document: &json::Root) {
    fs::write(
        project.0.join(MODEL),
        json::serialize::to_vec(document).unwrap(),
    )
    .unwrap();
}

fn external_fixture() -> (TestDirectory, json::Root) {
    let project = TestDirectory::new();
    fs::create_dir(project.0.join("models")).unwrap();
    fs::create_dir(project.0.join("buffers")).unwrap();
    let (manifest, bytes) = fixture_parts();
    let (vertices, indices) = bytes.split_at(96);
    fs::write(project.0.join("buffers/mesh data.bin"), vertices).unwrap();
    fs::write(
        project.0.join("models/indices.bin"),
        [indices, b"padding"].concat(),
    )
    .unwrap();

    let mut document: json::Root = json::deserialize::from_str(manifest).unwrap();
    let vertex_buffer = &mut document.buffers[0];
    vertex_buffer.uri = Some("../buffers/mesh%20data.bin".to_owned());
    vertex_buffer.byte_length = USize64(vertices.len() as u64);
    let mut index_buffer = vertex_buffer.clone();
    index_buffer.uri = Some("indices.bin".to_owned());
    index_buffer.byte_length = USize64(indices.len() as u64);
    document.buffers.push(index_buffer);
    document.buffer_views[1].buffer = json::Index::new(1);
    document.buffer_views[1].byte_offset = None;
    write_manifest(&project, &document);
    (project, document)
}

#[test]
fn matches_embedded_glb_when_vertices_and_indices_use_different_external_buffers() {
    let (project, _) = external_fixture();
    let mount = DirVfs::new(&project.0).unwrap();
    assert_eq!(
        load_static_model_gltf(&mount, MODEL).unwrap(),
        decode_static_model_glb(FIXTURE).unwrap(),
    );
}

#[test]
fn reports_the_resolved_buffer_path_for_missing_or_truncated_data() {
    let (project, _) = external_fixture();
    let index_file = project.0.join("models/indices.bin");
    let mount = DirVfs::new(&project.0).unwrap();
    fs::write(&index_file, [0_u8, 1]).unwrap();
    assert!(matches!(
        load_static_model_gltf(&mount, MODEL),
        Err(GltfLoadError::BufferRead { path, source })
            if path == "models/indices.bin" && source.kind() == io::ErrorKind::UnexpectedEof
    ));
    fs::remove_file(index_file).unwrap();
    assert!(matches!(
        load_static_model_gltf(&mount, MODEL),
        Err(GltfLoadError::BufferRead { path, source })
            if path == "models/indices.bin" && source.kind() == io::ErrorKind::NotFound
    ));
}

#[test]
fn rejects_a_view_that_fits_the_file_but_exceeds_the_declared_buffer() {
    let (project, mut document) = external_fixture();
    document.buffer_views[1].byte_length = USize64(4);
    write_manifest(&project, &document);
    let mount = DirVfs::new(&project.0).unwrap();
    assert!(matches!(
        load_static_model_gltf(&mount, MODEL),
        Err(GltfLoadError::Decode { path, .. }) if path == MODEL
    ));
}

#[test]
fn checks_the_combined_manifest_and_buffer_budget_before_reading_buffers() {
    let (project, mut document) = external_fixture();
    const LIMIT: u64 = 16 * 1024 * 1024;
    document.buffers[0].byte_length = USize64(LIMIT / 2);
    document.buffers[1].byte_length = USize64(LIMIT / 2);
    write_manifest(&project, &document);
    let mount = DirVfs::new(&project.0).unwrap();
    assert!(matches!(
        load_static_model_gltf(&mount, MODEL),
        Err(GltfLoadError::SourceBudget { path, limit }) if path == MODEL && limit as u64 == LIMIT
    ));
}

#[test]
fn rejects_a_buffer_uri_that_climbs_above_the_mount() {
    let (project, mut document) = external_fixture();
    document.buffers[0].uri = Some("../%2e%2e/outside.bin".to_owned());
    write_manifest(&project, &document);
    let mount = DirVfs::new(&project.0).unwrap();
    assert!(matches!(
        load_static_model_gltf(&mount, MODEL),
        Err(GltfLoadError::BufferUri { path, buffer: 0, .. }) if path == MODEL
    ));
}

#[cfg(unix)]
#[test]
fn refuses_a_buffer_symlink_to_another_mount() {
    use std::os::unix::fs::symlink;

    let (project, mut document) = external_fixture();
    let outside = TestDirectory::new();
    let file = outside.0.join("other.bin");
    fs::write(&file, &fixture_parts().1[..96]).unwrap();
    symlink(&file, project.0.join("models/alias.bin")).unwrap();
    document.buffers[0].uri = Some("alias.bin".to_owned());
    write_manifest(&project, &document);
    let mount = DirVfs::new(&project.0).unwrap();
    assert!(matches!(
        load_static_model_gltf(&mount, MODEL),
        Err(GltfLoadError::BufferRead { path, .. }) if path == "models/alias.bin"
    ));
}
