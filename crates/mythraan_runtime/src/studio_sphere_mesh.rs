use mythraan_math::{aabb::Aabb, glam::Vec3};
use mythraan_render::scene::Mesh;

use crate::{StudioCapsuleSize, StudioSphere};

pub(crate) fn ball_mesh() -> Mesh {
    rounded_mesh(StudioSphere::RADIUS, 0.0)
}

pub(crate) fn capsule_mesh() -> Mesh {
    capsule_mesh_for(StudioCapsuleSize::default())
}

pub(crate) fn capsule_mesh_for(size: StudioCapsuleSize) -> Mesh {
    rounded_mesh(size.radius(), size.half_segment())
}

fn rounded_mesh(radius: f32, half_segment: f32) -> Mesh {
    const LATITUDES: u16 = 16;
    const LONGITUDES: u16 = 32;
    let capsule = half_segment > 0.0;
    let last_row = LATITUDES + u16::from(capsule);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for row in 0..=last_row {
        let top = row <= LATITUDES / 2;
        let latitude = row - u16::from(capsule && !top);
        let angle = f32::from(latitude) / f32::from(LATITUDES) * std::f32::consts::PI;
        let (ring, y) = angle.sin_cos();
        let v = f32::from(row) / f32::from(last_row);
        for longitude in 0..=LONGITUDES {
            let u = f32::from(longitude) / f32::from(LONGITUDES);
            let (z, x) = (u * std::f32::consts::TAU).sin_cos();
            let normal = Vec3::new(ring * x, y, ring * z);
            let mut position = radius * normal;
            if capsule {
                position.y += if top { half_segment } else { -half_segment };
            }
            for value in position
                .to_array()
                .into_iter()
                .chain(normal.to_array())
                .chain([u, v])
            {
                vertices.extend(value.to_le_bytes());
            }
            if row == last_row || longitude == LONGITUDES {
                continue;
            }
            let a = row * (LONGITUDES + 1) + longitude;
            let b = a + LONGITUDES + 1;
            for triangle in [
                (row > 0).then_some([a, a + 1, b]),
                (row + 1 < last_row).then_some([a + 1, b + 1, b]),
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
            min: -Vec3::new(radius, radius + half_segment, radius),
            max: Vec3::new(radius, radius + half_segment, radius),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StudioCapsule;

    #[test]
    fn differently_sized_capsules_use_the_validated_bounds() {
        for (radius, height) in [(0.25, 1.2), (0.45, 1.6)] {
            let size = crate::StudioCapsuleSize::new(radius, height).unwrap();
            let mesh = capsule_mesh_for(size);
            assert_eq!(mesh.bounds.max, size.half_extents());
            let r = mesh.vertices.as_chunks::<32>().0.iter().map(|vertex| {
                let [x, y, z, ..] = *vertex.as_chunks::<4>().0 else {
                    panic!("vertex layout");
                };
                let p = Vec3::new(
                    f32::from_le_bytes(x),
                    f32::from_le_bytes(y),
                    f32::from_le_bytes(z),
                );
                (p - Vec3::Y * p.y.clamp(-size.half_segment(), size.half_segment())).length()
            });
            assert!(
                r.into_iter()
                    .all(|distance| (distance - radius).abs() < 1.0e-6)
            );
        }
    }

    #[test]
    fn capsule_display_mesh_matches_caps_and_cylinder() {
        let mesh = capsule_mesh();
        let (r, h) = (StudioCapsule::RADIUS, StudioCapsule::HALF_SEGMENT);
        assert_eq!(mesh.bounds.max, Vec3::new(r, h + r, r));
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
        for &p in &positions {
            let nearest = Vec3::Y * p.y.clamp(-h, h);
            assert!(((p - nearest).length() - r).abs() <= 1.0e-6);
        }
        assert!(positions.iter().any(|p| p.y == h));
        assert!(positions.iter().any(|p| p.y == -h));
    }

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
