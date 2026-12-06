use mythraan_assets::{GlbError, decode_static_glb};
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

#[test]
fn rotation_precedes_translation_and_rotates_normals_about_the_same_axis() {
    let source = decode_static_glb(FIXTURE).unwrap();
    let result = decode_static_glb(&with_node(
        r#""translation":[10,-2,4],"rotation":[0,0.70710678,0,0.70710678]"#,
    ))
    .unwrap();
    let rotation_y90 = |[x, y, z]: [f32; 3]| Vec3::new(z, y, -x);
    let offset = Vec3::new(10.0, -2.0, 4.0);
    assert_eq!(result.indices, [0, 1, 2]);
    assert_eq!(result.vertices.len(), source.vertices.len());
    for (original, transformed) in source.vertices.iter().zip(result.vertices) {
        assert!(
            Vec3::from_array(transformed.position)
                .abs_diff_eq(rotation_y90(original.position) + offset, 1.0e-6)
        );
        assert!(
            Vec3::from_array(transformed.normal).abs_diff_eq(rotation_y90(original.normal), 1.0e-6)
        );
        assert_eq!(
            transformed.uv.map(f32::to_bits),
            original.uv.map(f32::to_bits)
        );
    }
    assert!(
        result
            .bounds
            .min
            .abs_diff_eq(Vec3::new(7.0, 0.0, -1.0), 1.0e-6)
    );
    assert!(
        result
            .bounds
            .max
            .abs_diff_eq(Vec3::new(9.0, 1.0, 3.0), 1.0e-6)
    );
}

#[test]
fn rejects_invalid_node_quaternions() {
    for rotation in [
        r#""rotation":[0,0,0,0]"#,
        r#""rotation":[0.2,0,0,0.5]"#,
        r#""rotation":[0,0,0,1.01]"#,
    ] {
        assert!(matches!(
            decode_static_glb(&with_node(rotation)),
            Err(GlbError::Geometry(
                "node rotation must be a finite unit quaternion"
            ))
        ));
    }
}
