use super::{FIXTURE, TestDirectory, fixture_parts};
use gltf::json::{self, validation::USize64};
use mythraan_assets::{decode_static_model_glb, load_static_model_gltf};
use mythraan_core::vfs::DirVfs;
use std::fs;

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
