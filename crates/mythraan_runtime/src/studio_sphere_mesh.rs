use mythraan_math::{aabb::Aabb, glam::Vec3};
use mythraan_render::scene::Mesh;

use crate::StudioSphere;

pub(crate) fn ball_mesh() -> Mesh {
    const LATITUDES: u16 = 16;
    const LONGITUDES: u16 = 32;
    let radius = StudioSphere::RADIUS;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for latitude in 0..=LATITUDES {
        let v = f32::from(latitude) / f32::from(LATITUDES);
        let (ring, y) = (v * std::f32::consts::PI).sin_cos();
        for longitude in 0..=LONGITUDES {
            let u = f32::from(longitude) / f32::from(LONGITUDES);
            let (z, x) = (u * std::f32::consts::TAU).sin_cos();
            let normal = Vec3::new(ring * x, y, ring * z);
            for value in (radius * normal)
                .to_array()
                .into_iter()
                .chain(normal.to_array())
                .chain([u, v])
            {
                vertices.extend(value.to_le_bytes());
            }
            if latitude == LATITUDES || longitude == LONGITUDES {
                continue;
            }
            let a = latitude * (LONGITUDES + 1) + longitude;
            let b = a + LONGITUDES + 1;
            for triangle in [
                (latitude > 0).then_some([a, a + 1, b]),
                (latitude + 1 < LATITUDES).then_some([a + 1, b + 1, b]),
            ]
            .into_iter()
            .flatten()
            {
                indices.extend(triangle.into_iter().flat_map(u16::to_le_bytes));
            }
        }
    }
    Mesh {
        vertices: vertices.into_boxed_slice(),
        indices: indices.into_boxed_slice(),
        bounds: Aabb {
            min: Vec3::splat(-radius),
            max: Vec3::splat(radius),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sphere_display_mesh_uses_the_collider_radius_and_outward_triangles() {
        let mesh = ball_mesh();
        let positions: Vec<_> = mesh
            .vertices
            .as_chunks::<32>()
            .0
            .iter()
            .map(|vertex| {
                let floats = vertex.as_chunks::<4>().0;
                Vec3::from_array(std::array::from_fn(|axis| f32::from_le_bytes(floats[axis])))
            })
            .collect();
        assert!(positions.iter().all(|vertex| {
            (vertex.length() - StudioSphere::RADIUS).abs() < 1.0e-6
                && vertex.cmpge(mesh.bounds.min).all()
                && vertex.cmple(mesh.bounds.max).all()
        }));
        for indices in mesh.indices.as_chunks::<6>().0 {
            let [a, b, c] = std::array::from_fn(|corner| {
                let index = indices.as_chunks::<2>().0[corner];
                positions[usize::from(u16::from_le_bytes(index))]
            });
            assert!((b - a).cross(c - a).dot(a + b + c) > 0.0);
        }
        assert!(!mesh.indices.is_empty());
    }
}
