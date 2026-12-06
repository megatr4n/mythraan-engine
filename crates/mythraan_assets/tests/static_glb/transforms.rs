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

#[test]
fn nonuniform_scale_precedes_rotation_and_preserves_normal_orthogonality() {
    let source = decode_static_glb(FIXTURE).unwrap();
    let result = decode_static_glb(&with_node(
        r#""translation":[10,-2,4],"rotation":[0,0.70710678,0,0.70710678],"scale":[2,3,4]"#,
    ))
    .unwrap();
    let expected_normal = Vec3::new(-3.0, 8.0, 0.0).normalize();
    assert_eq!(result.indices, [0, 1, 2]);
    assert_eq!(result.vertices.len(), source.vertices.len());
    for (original, transformed) in source.vertices.iter().zip(&result.vertices) {
        let [x, y, z] = original.position;
        let expected = Vec3::new(4.0 * z + 10.0, 3.0 * y - 2.0, 4.0 - 2.0 * x);
        assert!(Vec3::from_array(transformed.position).abs_diff_eq(expected, 1.0e-6));
        assert!(Vec3::from_array(transformed.normal).abs_diff_eq(expected_normal, 1.0e-6));
        assert_eq!(
            transformed.uv.map(f32::to_bits),
            original.uv.map(f32::to_bits)
        );
    }
    assert!(
        result
            .bounds
            .min
            .abs_diff_eq(Vec3::new(-2.0, 4.0, -6.0), 1.0e-6)
    );
    assert!(
        result
            .bounds
            .max
            .abs_diff_eq(Vec3::new(6.0, 7.0, 2.0), 1.0e-6)
    );
}

#[test]
fn rejects_singular_trs_scale() {
    assert!(matches!(
        decode_static_glb(&with_node(r#""scale":[1,0,2]"#)),
        Err(GlbError::Geometry("node scale must be finite and nonzero"))
    ));
}

#[test]
fn repairs_every_face_winding_only_for_an_odd_number_of_negative_axes() {
    let (json, data) = fixture_parts();
    let json = json
        .replace("\"byteLength\":99", "\"byteLength\":102")
        .replace(
            "\"byteOffset\":96,\"byteLength\":3",
            "\"byteOffset\":96,\"byteLength\":6",
        )
        .replace(
            "\"componentType\":5121,\"count\":3",
            "\"componentType\":5121,\"count\":6",
        );
    let mut data = data.to_vec();
    data.extend([1, 2, 0]);
    for (scale, expected, y) in [
        (r#""scale":[2,3,-4]"#, [0, 2, 1, 1, 0, 2], 8.0),
        (r#""scale":[2,-3,-4]"#, [0, 1, 2, 1, 2, 0], -8.0),
    ] {
        let mesh = decode_static_glb(&glb(&node_json(&json, scale), &data)).unwrap();
        let normal = Vec3::new(0.0, y, 3.0).normalize();
        assert_eq!(mesh.indices, expected);
        for triangle in mesh.indices.chunks_exact(3) {
            let [a, b, c] = std::array::from_fn(|i| {
                Vec3::from_array(mesh.vertices[triangle[i] as usize].position)
            });
            let face = (b - a).cross(c - a).normalize();
            assert!(face.abs_diff_eq(normal, 1.0e-6));
            for &index in triangle {
                assert!(
                    Vec3::from_array(mesh.vertices[index as usize].normal)
                        .abs_diff_eq(face, 1.0e-6)
                );
            }
        }
    }
}

#[test]
fn column_major_matrix_matches_the_equivalent_reflected_trs() {
    let trs = decode_static_glb(&with_node(
        r#""translation":[10,-2,4],"rotation":[0,0.70710678,0,0.70710678],"scale":[2,3,-4]"#,
    ))
    .unwrap();
    let matrix = decode_static_glb(&with_node(
        r#""matrix":[0,0,-2,0, 0,3,0,0, -4,0,0,0, 10,-2,4,1]"#,
    ))
    .unwrap();
    assert_eq!(matrix.indices, [0, 2, 1]);
    assert_eq!(matrix.indices, trs.indices);
    assert!(matrix.bounds.min.abs_diff_eq(trs.bounds.min, 1.0e-6));
    assert!(matrix.bounds.max.abs_diff_eq(trs.bounds.max, 1.0e-6));
    assert_eq!(matrix.vertices.len(), trs.vertices.len());
    for (a, b) in matrix.vertices.iter().zip(trs.vertices) {
        assert!(Vec3::from_array(a.position).abs_diff_eq(Vec3::from_array(b.position), 1.0e-6));
        assert!(Vec3::from_array(a.normal).abs_diff_eq(Vec3::from_array(b.normal), 1.0e-6));
        assert_eq!(a.uv.map(f32::to_bits), b.uv.map(f32::to_bits));
    }
}

#[test]
fn rejects_sheared_projective_singular_and_mixed_node_matrices() {
    for matrix in [
        r#""matrix":[1,0,0,0, 0.25,1,0,0, 0,0,1,0, 0,0,0,1]"#,
        r#""matrix":[1,0,0,0.25, 0,1,0,0, 0,0,1,0, 0,0,0,1]"#,
        r#""matrix":[1,0,0,0, 0,0,0,0, 0,0,1,0, 0,0,0,1]"#,
    ] {
        assert!(matches!(
            decode_static_glb(&with_node(matrix)),
            Err(GlbError::Geometry(
                "node matrix must be a finite, nonsingular TRS"
            ))
        ));
    }
    let mixed = r#""matrix":[1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1],"scale":[1,1,1]"#;
    assert!(matches!(
        decode_static_glb(&with_node(mixed)),
        Err(GlbError::Unsupported(
            "expected one root with one transform representation"
        ))
    ));
}

#[test]
fn handles_scales_with_determinants_outside_the_f32_range() {
    let source = decode_static_glb(FIXTURE).unwrap();
    for (magnitude, encoded) in [
        (2.0_f32.powi(-80), "8.271806125530277e-25"),
        (2.0_f32.powi(80), "1.2089258196146292e24"),
    ] {
        let node = format!(r#""scale":[-{encoded},{encoded},{encoded}]"#);
        let mesh = decode_static_glb(&with_node(&node)).unwrap();
        let matrix =
            format!(r#""matrix":[-{encoded},0,0,0, 0,{encoded},0,0, 0,0,{encoded},0, 0,0,0,1]"#);
        assert_eq!(decode_static_glb(&with_node(&matrix)).unwrap(), mesh);
        let scale = Vec3::new(-magnitude, magnitude, magnitude);
        assert_eq!(mesh.indices, [0, 2, 1]);
        assert_eq!(mesh.vertices.len(), source.vertices.len());
        for (before, after) in source.vertices.iter().zip(mesh.vertices) {
            assert_eq!(
                Vec3::from_array(after.position),
                Vec3::from_array(before.position) * scale
            );
            assert!(
                Vec3::from_array(after.normal).abs_diff_eq(Vec3::from_array(before.normal), 1.0e-6)
            );
        }
    }
}

#[test]
fn rejects_transformed_positions_that_overflow_output_coordinates() {
    let glb = with_node(r#""scale":[3e38,1,1]"#);
    assert!(matches!(
        decode_static_glb(&glb),
        Err(GlbError::Geometry(
            "transformed position exceeds the finite f32 range"
        ))
    ));
}

#[test]
fn preserves_identity_geometry_and_accepts_rounded_unit_quaternions() {
    let source = decode_static_glb(FIXTURE).unwrap();
    for identity in [
        r#""matrix":[1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1]"#,
        r#""rotation":[0,0,0,-1],"scale":[1,1,1],"translation":[0,0,0]"#,
    ] {
        let mesh = decode_static_glb(&with_node(identity)).unwrap();
        assert_eq!(mesh, source);
        for (after, before) in mesh.vertices.iter().zip(&source.vertices) {
            assert_eq!(
                after.position.map(f32::to_bits),
                before.position.map(f32::to_bits)
            );
            assert_eq!(
                after.normal.map(f32::to_bits),
                before.normal.map(f32::to_bits)
            );
        }
    }
    let rotated = decode_static_glb(&with_node(r#""rotation":[0,-0.7071,0,-0.7071]"#)).unwrap();
    assert_eq!(rotated.indices, source.indices);
    assert!(
        rotated
            .vertices
            .iter()
            .zip(source.vertices)
            .all(|(after, before)| {
                let [x, y, z] = before.position;
                Vec3::from_array(after.position).abs_diff_eq(Vec3::new(z, y, -x), 1.0e-6)
            })
    );
}
