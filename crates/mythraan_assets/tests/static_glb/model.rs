use mythraan_assets::{GlbError, decode_static_glb, decode_static_model_glb};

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
