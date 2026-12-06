use mythraan_assets::decode_static_glb;
use mythraan_math::glam::Vec3;

use super::{FIXTURE, fixture_parts, glb};

fn node_json(json: &str, fields: &str) -> String {
    let original = "\"nodes\":[{\"mesh\":0}]";
    assert!(json.contains(original));
    json.replace(original, &format!("\"nodes\":[{{\"mesh\":0,{fields}}}]"))
}

fn with_node(fields: &str) -> Vec<u8> {
    let (json, data) = fixture_parts();
    glb(&node_json(json, fields), data)
}

#[test]
fn translation_moves_vertices_and_bounds_and_preserves_normals_and_uvs() {
    let original = decode_static_glb(FIXTURE).unwrap();
    let translated = decode_static_glb(&with_node(r#""translation":[10,-2,4]"#)).unwrap();
    let offset = Vec3::new(10.0, -2.0, 4.0);
    assert_eq!(translated.bounds.min, original.bounds.min + offset);
    assert_eq!(translated.bounds.max, original.bounds.max + offset);
    assert_eq!(translated.indices, original.indices);
    assert_eq!(translated.vertices.len(), original.vertices.len());
    for (source, result) in original.vertices.iter().zip(translated.vertices) {
        assert_eq!(
            Vec3::from_array(result.position),
            Vec3::from_array(source.position) + offset
        );
        assert_eq!(
            result.normal.map(f32::to_bits),
            source.normal.map(f32::to_bits)
        );
        assert_eq!(result.uv.map(f32::to_bits), source.uv.map(f32::to_bits));
    }
}
