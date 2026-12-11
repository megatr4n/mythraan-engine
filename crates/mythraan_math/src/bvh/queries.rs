use glam::{BVec3, DVec3};

use super::{Bvh, BvhNode};
use crate::aabb::Aabb;
use crate::frustum::Frustum;
use crate::ray::Ray;

struct RaySlabs {
    origin: DVec3,
    direction: DVec3,
    reciprocal: DVec3,
    parallel: BVec3,
    negative: BVec3,
    exact_reciprocal: bool,
}

impl RaySlabs {
    fn new(ray: Ray) -> Option<Self> {
        let (origin, direction) = ray.finite_components()?;
        // For f32 inputs promoted to f64, powers of two have exact reciprocals.
        // Masked parallel axes also have all fraction bits clear.
        const FRACTION_MASK: u64 = (1 << (f64::MANTISSA_DIGITS - 1)) - 1;
        let exact_reciprocal = direction
            .to_array()
            .iter()
            .all(|axis| axis.to_bits() & FRACTION_MASK == 0);
        Some(Self {
            origin,
            direction,
            reciprocal: direction.recip(),
            parallel: direction.cmpeq(DVec3::ZERO),
            negative: direction.cmplt(DVec3::ZERO),
            exact_reciprocal,
        })
    }

    fn entry<const EXACT_RECIPROCAL: bool>(&self, bounds: Aabb) -> Option<f32> {
        let min = bounds.min.as_dvec3();
        let max = bounds.max.as_dvec3();
        if (self.parallel & !(min.cmple(self.origin) & self.origin.cmple(max))).any() {
            return None;
        }

        let near_plane = DVec3::select(self.negative, max, min);
        let far_plane = DVec3::select(self.negative, min, max);
        let near = DVec3::select(
            self.parallel,
            DVec3::NEG_INFINITY,
            (near_plane - self.origin) * self.reciprocal,
        )
        .max_element()
        .max(0.0);
        let far = DVec3::select(
            self.parallel,
            DVec3::INFINITY,
            (far_plane - self.origin) * self.reciprocal,
        )
        .min_element();

        if EXACT_RECIPROCAL {
            return if near <= far {
                Ray::forward_hit(near)
            } else {
                None
            };
        }

        // Finite f32 inputs keep division and reciprocal products in f64 range.
        // Bound the difference from rounded division before deciding contact
        // or rounding to f32. Ambiguous cases use the original divisions.
        let near_error = near * (4.0 * f64::EPSILON);
        let far_error = far.abs() * (4.0 * f64::EPSILON);
        let lower = near - near_error;
        let upper = near + near_error;
        if lower > far + far_error {
            return None;
        }
        if upper <= far - far_error && lower as f32 == upper as f32 {
            return Ray::forward_hit(near);
        }
        Ray::intersect_slabs(self.origin, self.direction, min, max)
    }
}

impl Bvh {
    /// Returns the payload and first hit parameter of the nearest leaf box.
    ///
    /// A ray starting in a box hits it at zero. Equal parameters favor the
    /// smaller payload ID.
    #[must_use]
    pub fn raycast(&self, ray: &Ray) -> Option<(u32, f32)> {
        let slabs = RaySlabs::new(*ray)?;
        if slabs.exact_reciprocal {
            self.raycast_with(|bounds| slabs.entry::<true>(bounds))
        } else {
            self.raycast_with(|bounds| slabs.entry::<false>(bounds))
        }
    }

    fn raycast_with(&self, intersect: impl Fn(Aabb) -> Option<f32>) -> Option<(u32, f32)> {
        let entry = |index: usize| {
            let node = self.nodes().get(index)?;
            intersect(node.bounds()).map(|parameter| (node, parameter))
        };

        let mut closest = None;
        let mut current = entry(self.root_index()?);
        let mut pending = Vec::new();
        while let Some((node, parameter)) = current.take().or_else(|| pending.pop()) {
            if closest.is_some_and(|(_, best)| parameter > best) {
                continue;
            }

            match *node {
                BvhNode::Leaf { payload, .. } => {
                    if closest.is_none_or(|(best_id, best)| {
                        parameter < best || (parameter == best && payload < best_id)
                    }) {
                        closest = Some((payload, parameter));
                    }
                }
                BvhNode::Branch { left, right, .. } => {
                    current = match (entry(left), entry(right)) {
                        (Some(left), Some(right)) => {
                            let (near, far) = if left.1 <= right.1 {
                                (left, right)
                            } else {
                                (right, left)
                            };
                            if closest.is_none_or(|(_, best)| far.1 <= best) {
                                pending.push(far);
                            }
                            Some(near)
                        }
                        (left, right) => left.or(right),
                    };
                }
            }
        }

        closest
    }

    /// Returns one payload per leaf box overlapping or touching the query box.
    ///
    /// Payload IDs may repeat. Result order is unspecified.
    #[must_use]
    pub fn query_aabb(&self, query: &Aabb) -> Vec<u32> {
        self.query_bounds(|bounds| {
            bounds.min.cmple(query.max).all() && query.min.cmple(bounds.max).all()
        })
    }

    /// Returns one payload per leaf box that passes the frustum's plane tests.
    ///
    /// The result can include disjoint boxes near frustum edges. Payload IDs
    /// may repeat, and result order is unspecified.
    #[must_use]
    pub fn query_frustum(&self, frustum: &Frustum) -> Vec<u32> {
        self.query_bounds(|bounds| frustum.intersects_aabb(bounds))
    }

    fn query_bounds(&self, overlaps: impl Fn(&Aabb) -> bool) -> Vec<u32> {
        let mut payloads = Vec::new();
        let Some(root) = self.root_index() else {
            return payloads;
        };
        let mut pending = vec![root];

        while let Some(index) = pending.pop() {
            let Some(node) = self.nodes().get(index) else {
                continue;
            };
            if !overlaps(&node.bounds()) {
                continue;
            }

            match *node {
                BvhNode::Leaf { payload, .. } => payloads.push(payload),
                BvhNode::Branch { left, right, .. } => pending.extend([right, left]),
            }
        }

        payloads
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{
        Mat4, Vec3,
        camera::rh::{proj::directx, view::look_to_mat4},
    };

    #[test]
    fn raycast_preserves_corner_contacts_and_extreme_distances() {
        let point = |position| Aabb {
            min: position,
            max: position,
        };
        let corner = Vec3::new(49.0, -1.0, 1.0);
        let ray = Ray {
            origin: Vec3::ZERO,
            direction: corner,
        };
        for (ray, bounds, expected) in [
            (ray, point(corner), Some(1.0)),
            (ray, point(corner + Vec3::Y), None),
            (
                Ray {
                    origin: -Vec3::X * f32::MAX,
                    direction: Vec3::X * f32::MAX,
                },
                point(Vec3::X * f32::MAX),
                Some(2.0),
            ),
            (
                Ray {
                    origin: Vec3::ZERO,
                    direction: Vec3::new(f32::from_bits(1), -0.0, 0.0),
                },
                point(Vec3::X),
                None,
            ),
        ] {
            assert_eq!(ray.intersects_aabb(&bounds), expected);
            assert_eq!(
                Bvh::build([(bounds, 7)]).raycast(&ray),
                expected.map(|t| (7, t))
            );
        }
    }

    #[test]
    fn raycast_returns_nearest_payload_and_breaks_ties_by_id() {
        let near = Aabb {
            min: Vec3::new(4.0, 0.0, 0.0),
            max: Vec3::new(5.0, 1.0, 1.0),
        };
        let far = Aabb {
            min: Vec3::ZERO,
            max: Vec3::ONE,
        };
        let tree = Bvh::build([(near, 9), (far, 1), (near, 7)]);
        let ray = Ray {
            origin: Vec3::new(10.0, 0.5, 0.5),
            direction: -2.0 * Vec3::X,
        };

        assert_eq!(tree.raycast(&ray), Some((7, 2.5)));
        assert_eq!(
            tree.raycast(&Ray {
                origin: near.center(),
                ..ray
            }),
            Some((7, 0.0))
        );
        assert_eq!(
            tree.raycast(&Ray {
                direction: Vec3::X,
                ..ray
            }),
            None
        );
        assert_eq!(
            tree.raycast(&Ray {
                direction: Vec3::ZERO,
                ..ray
            }),
            None
        );
        assert_eq!(Bvh::default().raycast(&ray), None);
    }

    #[test]
    fn query_aabb_includes_face_contact_and_preserves_duplicate_payloads() {
        let bounds = Aabb {
            min: Vec3::ZERO,
            max: Vec3::ONE,
        };
        let inside = Aabb {
            min: Vec3::new(1.0, 0.5, 0.5),
            max: Vec3::new(1.0, 0.5, 0.5),
        };
        let outside = Aabb {
            min: Vec3::new(1.25, 0.0, 0.0),
            max: Vec3::new(2.0, 1.0, 1.0),
        };
        let tree = Bvh::build([(outside, 1), (bounds, 7), (inside, 7)]);

        assert_eq!(tree.query_aabb(&bounds), vec![7, 7]);
        assert!(Bvh::default().query_aabb(&bounds).is_empty());
    }

    #[test]
    fn query_frustum_keeps_visible_and_boundary_boxes() {
        let frustum = Frustum::from_view_projection(&Mat4::IDENTITY).unwrap();
        let inside = Aabb {
            min: Vec3::splat(0.25),
            max: Vec3::splat(0.5),
        };
        let touching = Aabb {
            min: Vec3::Z,
            max: Vec3::Z * 2.0,
        };
        let outside = Aabb {
            min: -Vec3::ONE,
            max: -Vec3::splat(0.25),
        };
        let tree = Bvh::build([(outside, 4), (inside, 2), (touching, 5)]);
        let mut hits = tree.query_frustum(&frustum);
        hits.sort_unstable();

        assert_eq!(hits, vec![2, 5]);
        assert!(Bvh::default().query_frustum(&frustum).is_empty());
    }

    struct Samples(u64);

    impl Samples {
        fn scalar(&mut self, min: f32, max: f32) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let fraction = (self.0 >> 40) as f32 / 16_777_216.0;
            min + (max - min) * fraction
        }

        fn vector(&mut self, min: f32, max: f32) -> Vec3 {
            Vec3::new(
                self.scalar(min, max),
                self.scalar(min, max),
                self.scalar(min, max),
            )
        }

        fn bounds(&mut self) -> Aabb {
            let min = self.vector(-8.0, 8.0);
            let max = min + self.vector(0.0, 3.0);
            Aabb { min, max }
        }
    }

    #[test]
    fn matches_brute_force_on_a_thousand_seeded_cases() {
        let mut samples = Samples(0x042a_1c3d_8574_30e9);
        for case in 0..1_000 {
            let items: Vec<_> = (0..case % 49)
                .map(|index| (samples.bounds(), index % 13))
                .collect();
            let tree = Bvh::build(items.iter().copied());
            let origin = samples.vector(-8.0, 8.0);
            let direction = match (case % 4, items.first()) {
                (0, Some((bounds, _))) => bounds.center() - origin,
                (1, _) => Vec3::Z,
                _ => samples.vector(-2.0, 2.0),
            };
            let ray = Ray { origin, direction };
            let expected_hit = items
                .iter()
                .filter_map(|(bounds, id)| ray.intersects_aabb(bounds).map(|t| (*id, t)))
                .min_by(|(id_a, t_a), (id_b, t_b)| t_a.total_cmp(t_b).then_with(|| id_a.cmp(id_b)));
            assert_eq!(tree.raycast(&ray), expected_hit, "raycast case {case}");

            let query = samples.bounds();
            let mut expected_boxes: Vec<_> = items
                .iter()
                .filter_map(|(bounds, id)| {
                    let overlaps = bounds.min.x <= query.max.x
                        && query.min.x <= bounds.max.x
                        && bounds.min.y <= query.max.y
                        && query.min.y <= bounds.max.y
                        && bounds.min.z <= query.max.z
                        && query.min.z <= bounds.max.z;
                    overlaps.then_some(*id)
                })
                .collect();
            let mut actual_boxes = tree.query_aabb(&query);
            expected_boxes.sort_unstable();
            actual_boxes.sort_unstable();
            assert_eq!(actual_boxes, expected_boxes, "AABB case {case}");

            let camera = samples.vector(-6.0, 6.0);
            let view = look_to_mat4(camera, Vec3::NEG_Z, Vec3::Y);
            let projection = if case % 2 == 0 {
                directx::perspective(std::f32::consts::FRAC_PI_3, 1.3, 0.5, 18.0)
            } else {
                directx::orthographic(-3.0, 4.0, -4.0, 3.0, 0.5, 18.0)
            };
            let frustum = Frustum::from_view_projection(&(projection * view)).unwrap();
            let mut expected_visible: Vec<_> = items
                .iter()
                .filter_map(|(bounds, id)| frustum.intersects_aabb(bounds).then_some(*id))
                .collect();
            let mut actual_visible = tree.query_frustum(&frustum);
            expected_visible.sort_unstable();
            actual_visible.sort_unstable();
            assert_eq!(actual_visible, expected_visible, "frustum case {case}");
        }
    }
}
