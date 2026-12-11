//! View frusta and volume tests.

use glam::{DVec3, Mat4, Vec3};

use crate::aabb::Aabb;
use crate::plane::Plane;

/// A view volume bounded by inward-facing planes with unit normals.
#[derive(Clone, Debug, PartialEq)]
pub struct Frustum {
    planes: [Plane; 5],
    depth_limit: Option<Plane>,
}

impl Frustum {
    /// Extracts world-space planes from a view-projection matrix with NDC depth in `[0, 1]`.
    ///
    /// Returns `None` for a non-finite matrix or a plane with a zero normal.
    #[must_use]
    pub fn from_view_projection(view_projection: &Mat4) -> Option<Self> {
        Self::from_clip_matrix(view_projection, false)
    }

    /// Extracts the five planes of an infinite reversed-Z perspective.
    ///
    /// The clip depth range is `[0, 1]`. The lower depth inequality is
    /// redundant for this projection and does not define a finite plane.
    /// Returns `None` if the projection is finite or invalid.
    #[must_use]
    pub fn from_infinite_reversed_view_projection(view_projection: &Mat4) -> Option<Self> {
        Self::from_clip_matrix(view_projection, true)
    }

    fn from_clip_matrix(view_projection: &Mat4, infinite: bool) -> Option<Self> {
        if !view_projection.is_finite() {
            return None;
        }

        let matrix = view_projection.as_dmat4();
        let x = matrix.row(0);
        let y = matrix.row(1);
        let z = matrix.row(2);
        let w = matrix.row(3);
        let depth_limit = if infinite {
            if z.truncate() != DVec3::ZERO || z.w <= 0.0 {
                return None;
            }
            None
        } else {
            Some(Plane::from_equation(z)?)
        };
        let planes = [
            Plane::from_equation(w + x)?,
            Plane::from_equation(w - x)?,
            Plane::from_equation(w + y)?,
            Plane::from_equation(w - y)?,
            Plane::from_equation(w - z)?,
        ];
        Some(Self {
            planes,
            depth_limit,
        })
    }

    fn planes(&self) -> impl Iterator<Item = &Plane> {
        self.planes.iter().chain(self.depth_limit.iter())
    }

    /// Returns whether a world-space point lies inside or on the boundary.
    #[must_use]
    pub fn contains_point(&self, point: Vec3) -> bool {
        let point = point.as_dvec3();
        self.planes().all(|plane| plane.keeps_point(point))
    }

    /// Returns false when any frustum plane excludes the entire world-space box.
    ///
    /// A true result includes boundary contact and can include disjoint boxes
    /// near frustum edges.
    #[must_use]
    pub fn intersects_aabb(&self, bounds: &Aabb) -> bool {
        let min = bounds.min.as_dvec3();
        let max = bounds.max.as_dvec3();
        self.planes().all(|plane| {
            let normal = plane.normal_f64();
            let furthest = DVec3::select(normal.cmpge(DVec3::ZERO), max, min);
            plane.keeps_point(furthest)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use glam::camera::rh::{proj::directx, view::look_to_mat4};

    use super::*;

    const CAMERA: Vec3 = Vec3::new(10.0, 2.0, 3.0);

    fn perspective() -> Frustum {
        let projection = directx::perspective(FRAC_PI_2, 1.0, 1.0, 9.0);
        Frustum::from_view_projection(&projection).unwrap()
    }

    fn orthographic() -> Frustum {
        let projection = directx::orthographic(-2.0, 2.0, -2.0, 2.0, 1.0, 9.0);
        let view = look_to_mat4(CAMERA, Vec3::X, Vec3::Y);
        Frustum::from_view_projection(&(projection * view)).unwrap()
    }

    #[test]
    fn perspective_planes_have_unit_normals() {
        let frustum = perspective();

        for plane in frustum.planes() {
            assert!((plane.normal_f64().length() - 1.0).abs() < 1.0e-12);
        }
    }

    #[test]
    fn perspective_clips_points_against_each_plane() {
        let frustum = perspective();

        for point in [
            Vec3::new(3.0, 0.0, -4.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(0.0, 0.0, -9.0),
        ] {
            assert!(frustum.contains_point(point), "{point:?}");
        }
        for point in [
            Vec3::new(-5.0, 0.0, -4.0),
            Vec3::new(5.0, 0.0, -4.0),
            Vec3::new(0.0, -5.0, -4.0),
            Vec3::new(0.0, 5.0, -4.0),
            Vec3::new(0.0, 0.0, -0.75),
            Vec3::new(0.0, 0.0, -10.0),
            Vec3::new(0.0, 0.0, 1.0),
        ] {
            assert!(!frustum.contains_point(point), "{point:?}");
        }
    }

    #[test]
    fn perspective_keeps_a_box_crossing_a_side_plane() {
        let frustum = perspective();
        let crossing = Aabb {
            min: Vec3::new(3.75, -0.5, -4.25),
            max: Vec3::new(5.0, 0.5, -3.75),
        };
        let outside = Aabb {
            min: Vec3::new(3.75, -0.5, -2.25),
            max: Vec3::new(5.0, 0.5, -1.75),
        };

        assert!(frustum.intersects_aabb(&crossing));
        assert!(!frustum.intersects_aabb(&outside));
    }

    #[test]
    fn orthographic_points_follow_the_translated_and_rotated_camera() {
        let frustum = orthographic();
        let point_on_side = Vec3::new(4.0, 0.0, -2.0);

        assert!(frustum.contains_point(CAMERA + Vec3::X));
        assert!(frustum.contains_point(CAMERA + Vec3::X * 9.0));
        assert!(frustum.contains_point(CAMERA + point_on_side));
        assert!(!frustum.contains_point(CAMERA + point_on_side - Vec3::Z * 0.25));
        assert!(!frustum.contains_point(CAMERA));
        assert!(!frustum.contains_point(CAMERA + Vec3::X * 10.0));
    }

    #[test]
    fn orthographic_keeps_boxes_touching_the_near_plane() {
        let frustum = orthographic();
        let touching = Aabb {
            min: CAMERA + Vec3::new(0.0, -0.25, -0.25),
            max: CAMERA + Vec3::new(1.0, 0.25, 0.25),
        };
        let outside = Aabb {
            max: touching.max - Vec3::X * 0.25,
            ..touching
        };

        assert!(frustum.intersects_aabb(&touching));
        assert!(!frustum.intersects_aabb(&outside));
    }

    #[test]
    fn rejects_invalid_view_projection_matrices() {
        assert_eq!(Frustum::from_view_projection(&Mat4::ZERO), None);
        assert_eq!(Frustum::from_view_projection(&Mat4::NAN), None);
    }

    #[test]
    fn infinite_reversed_depth_keeps_distant_objects_and_rejects_the_near_side() {
        use crate::camera::reversed_perspective;
        let projection = reversed_perspective(FRAC_PI_2, 1.0, 0.5).unwrap();
        let frustum = Frustum::from_infinite_reversed_view_projection(&projection).unwrap();
        assert_eq!(frustum.planes().count(), 5);
        assert!(frustum.contains_point(Vec3::new(0.0, 0.0, -1_000_000.0)));
        assert!(frustum.contains_point(Vec3::new(0.0, 0.0, -0.5)));
        assert!(!frustum.contains_point(Vec3::new(0.0, 0.0, -0.25)));
        assert!(!frustum.contains_point(Vec3::Z));
        assert!(
            Frustum::from_infinite_reversed_view_projection(&directx::perspective(
                FRAC_PI_2, 1.0, 1.0, 9.0
            ))
            .is_none()
        );
    }

    #[test]
    fn infinite_reversed_culling_keeps_exact_side_contact() {
        let projection =
            crate::camera::reversed_perspective(60.0_f32.to_radians(), 323.0 / 540.0, 0.1).unwrap();
        let z = -projection.x_axis.x;
        let bounds = Aabb {
            min: Vec3::new(1.0, 0.0, z),
            max: Vec3::new(1.25, 0.25, z + 0.03125),
        };
        let clip = projection.as_dmat4() * bounds.min.as_dvec3().extend(1.0);
        assert_eq!(clip.x, clip.w);
        let frustum = Frustum::from_infinite_reversed_view_projection(&projection).unwrap();
        assert!(frustum.intersects_aabb(&bounds));
        assert!(!frustum.intersects_aabb(&Aabb {
            min: bounds.min + Vec3::X * 0.001,
            max: bounds.max,
        }));
    }

    #[test]
    fn transformed_small_boxes_at_large_coordinates_match_clip_corners() {
        use crate::camera::reversed_perspective;
        let projection = reversed_perspective(60.0_f32.to_radians(), 1.0, 0.1).unwrap();
        let local = Aabb {
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        };
        for z in [-4_194_304.0, -2_097_152.0, 2_097_152.0, 4_194_304.0] {
            for depth in [0.18, 0.22, 0.34] {
                let eye = Vec3::new(0.0, 0.0, z);
                let model = Mat4::from_scale_rotation_translation(
                    Vec3::new(0.08, 0.08, depth),
                    glam::Quat::IDENTITY,
                    eye,
                );
                let vp = projection * Mat4::from_translation(-eye);
                let frustum = Frustum::from_infinite_reversed_view_projection(&vp).unwrap();
                let clip = vp.as_dmat4() * model.as_dmat4();
                let outside_near = (0..8).all(|corner| {
                    let point = DVec3::new(
                        if corner & 1 == 0 { -0.5 } else { 0.5 },
                        if corner & 2 == 0 { -0.5 } else { 0.5 },
                        if corner & 4 == 0 { -0.5 } else { 0.5 },
                    );
                    let projected = clip * point.extend(1.0);
                    projected.z > projected.w
                });
                if !outside_near {
                    assert!(
                        frustum.intersects_aabb(&local.transformed(&model)),
                        "box intersects the near plane at camera z={z}, depth={depth}",
                    );
                }
            }
        }
    }

    #[test]
    fn infinite_reversed_culling_matches_an_eight_corner_clip_oracle() {
        use crate::camera::reversed_perspective;
        let mut seed = 0x8d24_341bu32;
        let mut scalar = |min: f32, max: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            min + (max - min) * ((seed >> 8) as f32 / (1u32 << 24) as f32)
        };
        let mut vector =
            |min: f32, max: f32| Vec3::new(scalar(min, max), scalar(min, max), scalar(min, max));
        let cases = if cfg!(miri) { 128 } else { 4096 };
        let projection = reversed_perspective(1.05, 1.65, 0.1).unwrap();
        let mut rejected = 0;
        let mut kept = 0;
        for _ in 0..cases {
            let eye = vector(-8.0, 8.0);
            let direction = vector(-1.0, 1.0).normalize();
            let vp = projection * look_to_mat4(eye, direction, Vec3::Y);
            let frustum = Frustum::from_infinite_reversed_view_projection(&vp).unwrap();
            let center = vector(-50.0, 50.0);
            let extents = vector(0.0, 9.0);
            let bounds = Aabb {
                min: center - extents,
                max: center + extents,
            };
            let matrix = vp.as_dmat4();
            let mut outside = [true; 6];
            for corner in 0..8 {
                let point = glam::DVec3::new(
                    f64::from(if corner & 1 == 0 {
                        bounds.min.x
                    } else {
                        bounds.max.x
                    }),
                    f64::from(if corner & 2 == 0 {
                        bounds.min.y
                    } else {
                        bounds.max.y
                    }),
                    f64::from(if corner & 4 == 0 {
                        bounds.min.z
                    } else {
                        bounds.max.z
                    }),
                );
                let p = matrix * point.extend(1.0);
                let tests = [
                    p.x < -p.w,
                    p.x > p.w,
                    p.y < -p.w,
                    p.y > p.w,
                    p.z < 0.0,
                    p.z > p.w,
                ];
                for (all_outside, corner_outside) in outside.iter_mut().zip(tests) {
                    *all_outside &= corner_outside;
                }
            }
            let keep = !outside.contains(&true);
            assert_eq!(frustum.intersects_aabb(&bounds), keep);
            kept += usize::from(keep);
            rejected += usize::from(!keep);
        }
        assert!(kept > 0 && rejected > 0);
    }
}
