//! Static GLB acceptance tests without a GPU.

use mythraan_assets::{GlbError, StaticVertex, decode_static_glb};
use mythraan_math::{aabb::Aabb, glam::Vec3};

const FIXTURE: &[u8] = include_bytes!("data/asymmetric.glb");

fn fixture_parts() -> (&'static str, &'static [u8]) {
    let json_len = u32::from_le_bytes(FIXTURE[12..16].try_into().unwrap()) as usize;
    let binary_header = 20 + json_len;
    (
        std::str::from_utf8(&FIXTURE[20..binary_header])
            .unwrap()
            .trim_end(),
        &FIXTURE[binary_header + 8..][..99],
    )
}

fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut bytes = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
    for (tag, data, padding) in [(b"JSON", json.as_bytes(), b' '), (b"BIN\0", bin, 0)] {
        let padded = data.len().next_multiple_of(4);
        bytes.extend(u32::try_from(padded).unwrap().to_le_bytes());
        bytes.extend(tag);
        bytes.extend(data);
        bytes.resize(bytes.len() + padded - data.len(), padding);
    }
    let length = u32::try_from(bytes.len()).unwrap();
    bytes[8..12].copy_from_slice(&length.to_le_bytes());
    bytes
}

#[test]
fn decodes_asymmetric_geometry_in_its_source_coordinates() {
    let mesh = decode_static_glb(FIXTURE).unwrap();
    let normal = [0.0, 0.894_427_2, -0.447_213_6];
    assert_eq!(
        mesh.vertices,
        [
            StaticVertex {
                position: [1.0, 2.0, -3.0],
                normal,
                uv: [0.0, 0.0],
            },
            StaticVertex {
                position: [1.0, 3.0, -1.0],
                normal,
                uv: [0.0, 1.0],
            },
            StaticVertex {
                position: [5.0, 2.0, -3.0],
                normal,
                uv: [1.0, 0.0],
            },
        ]
    );
    assert_eq!(mesh.indices, [0, 1, 2]);
    assert_eq!(
        mesh.bounds,
        Aabb {
            min: Vec3::new(1.0, 2.0, -3.0),
            max: Vec3::new(5.0, 3.0, -1.0),
        }
    );
    let [a, b, c] =
        std::array::from_fn(|i| Vec3::from_array(mesh.vertices[mesh.indices[i] as usize].position));
    assert!(
        (b - a)
            .cross(c - a)
            .normalize()
            .dot(Vec3::from_array(normal))
            > 0.9999
    );
}

#[test]
fn decodes_all_three_unsigned_index_widths_without_changing_winding() {
    let expected = decode_static_glb(FIXTURE).unwrap();
    let (json, data) = fixture_parts();
    for (component, width) in [(5121, 1), (5123, 2), (5125, 4)] {
        let mut binary = data[..96].to_vec();
        for index in [0_u32, 1, 2] {
            binary.extend(&index.to_le_bytes()[..width]);
        }
        let json = json
            .replace(
                "\"byteLength\":99",
                &format!("\"byteLength\":{}", binary.len()),
            )
            .replace(
                "\"byteOffset\":96,\"byteLength\":3",
                &format!("\"byteOffset\":96,\"byteLength\":{}", width * 3),
            )
            .replace(
                "\"componentType\":5121",
                &format!("\"componentType\":{component}"),
            );
        assert_eq!(decode_static_glb(&glb(&json, &binary)).unwrap(), expected);
    }
}

#[test]
fn decodes_normalized_integer_uvs_and_defaults_absent_uvs() {
    let expected = decode_static_glb(FIXTURE).unwrap();
    let (json, data) = fixture_parts();
    for (component, max) in [(5121, 255_u16), (5123, 65_535)] {
        let json = json.replace(
            "\"componentType\":5126,\"count\":3,\"type\":\"VEC2\"",
            &format!(
                "\"componentType\":{component},\"count\":3,\"type\":\"VEC2\",\"normalized\":true"
            ),
        );
        let mut binary = data.to_vec();
        for (index, uv) in [[0, 0], [0, max], [max, 0]].into_iter().enumerate() {
            let start = index * 32 + 24;
            if component == 5121 {
                binary[start..start + 2].copy_from_slice(&uv.map(|value| value as u8));
            } else {
                for (axis, value) in uv.into_iter().enumerate() {
                    binary[start + axis * 2..][..2].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        assert_eq!(decode_static_glb(&glb(&json, &binary)).unwrap(), expected);
    }
    let no_uv = glb(&json.replace(",\"TEXCOORD_0\":2", ""), data);
    let mut expected = expected;
    for vertex in &mut expected.vertices {
        vertex.uv = [0.0; 2];
    }
    assert_eq!(decode_static_glb(&no_uv).unwrap(), expected);
}

#[test]
fn rejects_bad_container_lengths_and_chunk_boundaries() {
    let mut undersized = FIXTURE.to_vec();
    undersized[8..12].copy_from_slice(&8_u32.to_le_bytes());
    assert!(matches!(
        decode_static_glb(&undersized),
        Err(GlbError::Container(_))
    ));

    let (manifest, data) = fixture_parts();
    let mut truncated = glb(manifest, data);
    truncated.truncate(truncated.len() - 4);
    let total = u32::try_from(truncated.len()).unwrap();
    truncated[8..12].copy_from_slice(&total.to_le_bytes());
    assert!(matches!(
        decode_static_glb(&truncated),
        Err(GlbError::Container(_))
    ));

    let mut trailing = FIXTURE.to_vec();
    trailing.extend([0; 4]);
    let total = u32::try_from(trailing.len()).unwrap();
    trailing[8..12].copy_from_slice(&total.to_le_bytes());
    assert!(matches!(
        decode_static_glb(&trailing),
        Err(GlbError::Container(_))
    ));

    let mut unaligned = FIXTURE.to_vec();
    let json_length = u32::from_le_bytes(FIXTURE[12..16].try_into().unwrap());
    unaligned[12..16].copy_from_slice(&(json_length - 1).to_le_bytes());
    assert!(matches!(
        decode_static_glb(&unaligned),
        Err(GlbError::Container(_))
    ));
}

#[test]
fn checks_the_position_reference_before_library_validation() {
    let (json, data) = fixture_parts();
    let invalid = json.replace("\"POSITION\":0", "\"POSITION\":4294967295");
    assert!(matches!(
        decode_static_glb(&glb(&invalid, data)),
        Err(GlbError::Document(_))
    ));
}

#[test]
fn rejects_overflowing_layouts_and_invalid_geometry() {
    let (json, data) = fixture_parts();
    for (old, new) in [
        ("\"byteOffset\":96,", "\"byteOffset\":18446744073709551615,"),
        ("\"byteLength\":96", "\"byteLength\":100"),
        ("\"byteLength\":96", "\"byteLength\":60"),
        ("\"byteStride\":32", "\"byteStride\":8"),
        ("\"byteStride\":32", "\"byteStride\":31"),
        ("\"byteOffset\":12", "\"byteOffset\":13"),
        ("\"count\":3", "\"count\":0"),
        ("\"count\":3", "\"count\":18446744073709551615"),
        ("\"count\":3", "\"count\":2"),
    ] {
        let invalid = json.replace(old, new);
        let err = decode_static_glb(&glb(&invalid, data)).unwrap_err();
        assert!(
            matches!(err, GlbError::Geometry(_) | GlbError::Document(_)),
            "{new} produced {err}"
        );
    }

    let mismatched = json.replace(
        "\"byteOffset\":12,\"componentType\":5126,\"count\":3",
        "\"byteOffset\":12,\"componentType\":5126,\"count\":2",
    );
    assert!(matches!(
        decode_static_glb(&glb(&mismatched, data)),
        Err(GlbError::Geometry("attribute counts differ"))
    ));
    for (start, invalid) in [(0, f32::NAN), (16, 0.0), (24, f32::INFINITY)] {
        let mut invalid_data = data.to_vec();
        invalid_data[start..start + 4].copy_from_slice(&invalid.to_le_bytes());
        assert!(matches!(
            decode_static_glb(&glb(json, &invalid_data)),
            Err(GlbError::Geometry(_))
        ));
    }
    let mut invalid_index = data.to_vec();
    invalid_index[98] = 3;
    assert!(matches!(
        decode_static_glb(&glb(json, &invalid_index)),
        Err(GlbError::Geometry(
            "triangle index outside the vertex range"
        ))
    ));
}

#[test]
fn rejects_static_geometry_outside_the_supported_subset() {
    let (json, data) = fixture_parts();
    for (old, new) in [
        (
            "\"buffers\":[{\"byteLength\":99}]",
            "\"buffers\":[{\"byteLength\":99,\"uri\":\"external.bin\"}]",
        ),
        (
            "\"scene\":0",
            "\"scene\":0,\"extensionsRequired\":[\"KHR_draco_mesh_compression\"]",
        ),
        (
            "\"nodes\":[{\"mesh\":0}]",
            "\"nodes\":[{\"mesh\":0,\"translation\":[1,0,0]}]",
        ),
        (
            "\"nodes\":[{\"mesh\":0}]",
            "\"nodes\":[{\"mesh\":0,\"rotation\":[0,0,0,0]}]",
        ),
        ("\"indices\":3", "\"indices\":3,\"mode\":5"),
        (
            "\"indices\":3",
            "\"indices\":3},{\"attributes\":{\"POSITION\":0},\"indices\":3",
        ),
        (",\"indices\":3", ""),
        (
            "\"type\":\"SCALAR\"",
            "\"type\":\"SCALAR\",\"sparse\":{\"count\":1,\"indices\":{\"bufferView\":1,\"componentType\":5121},\"values\":{\"bufferView\":1}}",
        ),
    ] {
        let invalid = json.replace(old, new);
        assert_ne!(invalid, json);
        let error = decode_static_glb(&glb(&invalid, data)).unwrap_err();
        assert!(
            matches!(error, GlbError::Unsupported(_)),
            "{new} produced {error}"
        );
    }
}

#[test]
fn calculates_bounds_from_vertices_instead_of_trusting_json() {
    let (json, data) = fixture_parts();
    let incorrect = json.replace(
        "\"min\":[1,2,-3],\"max\":[5,3,-1]",
        "\"min\":[0,0,0],\"max\":[0,0,0]",
    );
    assert_eq!(
        decode_static_glb(&glb(&incorrect, data)).unwrap().bounds,
        decode_static_glb(FIXTURE).unwrap().bounds,
    );
}
