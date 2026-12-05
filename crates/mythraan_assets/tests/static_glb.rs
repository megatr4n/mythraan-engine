//! Static GLB acceptance tests without a GPU.

use mythraan_assets::{StaticVertex, decode_static_glb};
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
