use mythraan_assets::{GlbError, decode_static_glb, decode_static_model_glb};
use mythraan_math::glam::Vec3;

use crate::support::{FIXTURE, fixture_parts, glb};

#[test]
fn imports_primitives_in_source_order_and_keeps_the_single_mesh_api_strict() {
    let (json, data) = fixture_parts();
    let json = json.replace(
        "\"indices\":3}",
        "\"indices\":3},{\"attributes\":{\"POSITION\":0,\"NORMAL\":1},\"indices\":3}",
    );
    let bytes = glb(&json, data);
    let mesh = decode_static_glb(FIXTURE).unwrap();
    let model = decode_static_model_glb(&bytes).unwrap();
    let [first, second] = model.parts.as_slice() else {
        panic!("expected exactly two parts");
    };
    assert_eq!(
        (first.node_index, first.mesh_index, first.primitive_index),
        (0, 0, 0)
    );
    assert_eq!(
        (second.node_index, second.mesh_index, second.primitive_index),
        (0, 0, 1)
    );
    assert_eq!(first.geometry, mesh);
    assert_eq!(model.bounds, mesh.bounds);
    assert_eq!(second.geometry.indices, mesh.indices);
    assert!(
        second
            .geometry
            .vertices
            .iter()
            .all(|vertex| vertex.uv == [0.0; 2])
    );
    assert!(matches!(
        decode_static_glb(&bytes),
        Err(GlbError::Unsupported("expected one primitive"))
    ));
}

#[test]
fn validates_the_position_reference_of_every_primitive() {
    let (json, data) = fixture_parts();
    let json = json.replace(
        "\"indices\":3}",
        "\"indices\":3},{\"attributes\":{\"POSITION\":4294967295},\"indices\":3}",
    );
    assert!(matches!(
        decode_static_model_glb(&glb(&json, data)),
        Err(GlbError::Document(message)) if message == "missing or invalid POSITION reference"
    ));
}

fn scene_fixture(scenes: &str, nodes: &str) -> String {
    let (json, _) = fixture_parts();
    json.replace(
        "\"scenes\":[{\"nodes\":[0]}]",
        &format!("\"scenes\":[{scenes}]"),
    )
    .replace("\"nodes\":[{\"mesh\":0}]", &format!("\"nodes\":[{nodes}]"))
}

#[test]
fn imports_shared_mesh_instances_in_the_listed_root_order() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(
        r#"{"nodes":[1,0]}"#,
        r#"{"mesh":0,"translation":[3,0,0]},{"mesh":0,"translation":[-3,0,0]}"#,
    );
    let bytes = glb(&json, data);
    let model = decode_static_model_glb(&bytes).unwrap();
    assert_eq!(decode_static_model_glb(&bytes).unwrap(), model);
    let [first, second] = model.parts.as_slice() else {
        panic!("expected exactly two mesh instances");
    };
    assert_eq!((first.node_index, first.mesh_index), (1, 0));
    assert_eq!((second.node_index, second.mesh_index), (0, 0));
    assert_eq!(first.geometry.vertices[0].position, [-2.0, 2.0, -3.0]);
    assert_eq!(second.geometry.vertices[0].position, [4.0, 2.0, -3.0]);
    assert_eq!(model.bounds.min, Vec3::new(-2.0, 2.0, -3.0));
    assert_eq!(model.bounds.max, Vec3::new(8.0, 3.0, -1.0));
}

#[test]
fn selects_the_declared_default_or_the_only_scene() {
    let (json, data) = fixture_parts();
    let default_mesh =
        decode_static_model_glb(&glb(&json.replace("\"scene\":0,", ""), data)).unwrap();
    assert_eq!(default_mesh.parts[0].node_index, 0);

    let two_scenes = scene_fixture(r#"{"nodes":[0]},{"nodes":[1]}"#, r#"{"mesh":0},{"mesh":0}"#);
    let selected = decode_static_model_glb(&glb(
        &two_scenes.replace("\"scene\":0", "\"scene\":1"),
        data,
    ))
    .unwrap();
    assert_eq!(selected.parts.len(), 1);
    assert_eq!(selected.parts[0].node_index, 1);
    assert!(matches!(
        decode_static_model_glb(&glb(&two_scenes.replace("\"scene\":0,", ""), data)),
        Err(GlbError::Unsupported(
            "expected a default scene or exactly one scene"
        ))
    ));
}
