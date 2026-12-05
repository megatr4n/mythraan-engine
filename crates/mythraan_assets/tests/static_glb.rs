//! Static GLB acceptance tests without a GPU.

use mythraan_assets::{StaticVertex, decode_static_glb};
use mythraan_math::{aabb::Aabb, glam::Vec3};

const FIXTURE: &[u8] = include_bytes!("data/asymmetric.glb");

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
