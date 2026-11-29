use mythraan_math::glam::Vec3;

pub(crate) const VERTEX_STRIDE: u64 = 32;
pub(crate) const INDEX_COUNT: u32 = 36;
pub(crate) const VERTEX_BYTES: usize = VERTEX_COUNT * VERTEX_STRIDE as usize;
const VERTEX_COUNT: usize = 24;

struct Vertex {
    position: Vec3,
    normal: Vec3,
    uv: [f32; 2],
}

fn vertices() -> [Vertex; VERTEX_COUNT] {
    let axes = [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    let quad = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    std::array::from_fn(|i| {
        let (normal, right, up) = axes[i / 4];
        let [u, v] = quad[i % 4];
        Vertex {
            position: normal * 0.5 + right * (u - 0.5) + up * (v - 0.5),
            normal,
            uv: [u, 1.0 - v],
        }
    })
}

fn indices() -> [u16; INDEX_COUNT as usize] {
    let quad = [0, 1, 2, 0, 2, 3];
    std::array::from_fn(|i| (i / 6 * 4) as u16 + quad[i % 6])
}

pub(crate) fn vertex_bytes() -> [u8; VERTEX_BYTES] {
    let mut bytes = [0; VERTEX_BYTES];
    let values = vertices().into_iter().flat_map(|vertex| {
        vertex
            .position
            .to_array()
            .into_iter()
            .chain(vertex.normal.to_array())
            .chain(vertex.uv)
    });
    for (slot, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *slot = value.to_le_bytes();
    }
    bytes
}

pub(crate) fn index_bytes(reverse_triangles: bool) -> [u8; INDEX_COUNT as usize * 2] {
    let indices = indices();
    let triangles = indices.as_chunks::<3>().0;
    let mut bytes = [0; INDEX_COUNT as usize * 2];
    for (i, triangle) in bytes.as_chunks_mut::<6>().0.iter_mut().enumerate() {
        let source = if reverse_triangles {
            triangles.len() - 1 - i
        } else {
            i
        };
        let [a, b, c] = triangles[source];
        triangle[..2].copy_from_slice(&a.to_le_bytes());
        triangle[2..4].copy_from_slice(&b.to_le_bytes());
        triangle[4..].copy_from_slice(&c.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_triangle_winds_outward_and_agrees_with_all_three_normals() {
        let vertices = vertices();
        for (i, &[a, b, c]) in indices().as_chunks::<3>().0.iter().enumerate() {
            let [a, b, c] = [a, b, c].map(|index| &vertices[usize::from(index)]);
            let cross = (b.position - a.position).cross(c.position - a.position);
            for vertex in [a, b, c] {
                assert_eq!(cross, vertex.normal, "triangle {i}");
                assert_eq!(vertex.position.dot(vertex.normal), 0.5);
            }
        }
    }

    #[test]
    fn vertex_upload_is_interleaved_and_reversed_order_keeps_winding() {
        let bytes = vertex_bytes();
        let values = bytes.as_chunks::<4>().0;
        let first = vertices();
        let expected = first[0]
            .position
            .to_array()
            .into_iter()
            .chain(first[0].normal.to_array())
            .chain(first[0].uv);
        assert!(
            values[..8]
                .iter()
                .map(|&v| f32::from_le_bytes(v))
                .eq(expected)
        );
        let ordered = index_bytes(false);
        let reversed = index_bytes(true);
        assert!(
            ordered
                .as_chunks::<6>()
                .0
                .iter()
                .eq(reversed.as_chunks::<6>().0.iter().rev())
        );
    }
}
