//! Stable, forward-depth orthographic projection for a directional shadow map.

use mythraan_math::{
    aabb::Aabb,
    camera::Camera,
    glam::{
        DMat4, DVec2, DVec3, Mat4,
        dcamera::rh::{proj::directx::orthographic, view::look_to_mat4},
    },
};

/// Receiver start, end and map size for the near and far Studio cascades.
pub const CASCADES: [(f64, f64, u32); 2] = [(0.1, 11.0, 1024), (9.0, 30.0, 2048)];

/// The light-space footprint of a finite camera frustum.
#[derive(Clone, Copy, Debug)]
pub struct ShadowFit {
    basis: DMat4,
    center: DVec2,
    depth_min: f64,
    depth_max: f64,
    /// Radius of the sphere enclosing the receiver frustum.
    pub radius: f64,
    /// Half-width of the padded square footprint.
    pub half_width: f64,
    /// World-space side length of one shadow texel.
    pub texel: f64,
}

impl ShadowFit {
    /// Fits the scene camera (60 degree vertical field of view and 0.1 m near plane).
    /// All fitting and culling arithmetic uses metres in double precision.
    pub fn new(
        camera: Camera,
        aspect: f64,
        distance: f64,
        light: DVec3,
        resolution: u32,
    ) -> Option<Self> {
        Self::slice(camera, aspect, [0.1, distance], light, resolution)
    }

    /// Fits a finite slice of the scene camera in double precision.
    pub fn slice(
        camera: Camera,
        aspect: f64,
        [near, distance]: [f64; 2],
        light: DVec3,
        resolution: u32,
    ) -> Option<Self> {
        if !aspect.is_finite()
            || aspect <= 0.0
            || !distance.is_finite()
            || !near.is_finite()
            || near <= 0.0
            || distance <= near
            || resolution <= 8
        {
            return None;
        }
        let light = light.try_normalize()?;
        let up = if light.y.abs() < 0.99 {
            DVec3::Y
        } else {
            DVec3::X
        };
        let basis = look_to_mat4(DVec3::ZERO, -light, up);
        let tan = 1.0 / 3.0_f64.sqrt();
        let middle = (distance + near) * 0.5;
        let radius =
            DVec3::new(distance * tan * aspect, distance * tan, distance - middle).length();
        let n = f64::from(resolution);
        let half_width = (radius / (1.0 - 8.0 / n)).max(n / 128.0);
        let texel = 2.0 * half_width / n;
        let orientation = camera.orientation().as_dquat().normalize();
        let center = basis
            .transform_point3(camera.position().as_dvec3() + orientation * (DVec3::NEG_Z * middle));
        let fit = Self {
            basis,
            center: (center.truncate() / texel).round() * texel,
            depth_min: center.z - radius,
            depth_max: center.z + radius,
            radius,
            half_width,
            texel,
        };
        (fit.center.is_finite() && fit.depth_min.is_finite() && fit.depth_max.is_finite())
            .then_some(fit)
    }

    fn interval(&self, aabb: &Aabb) -> (DVec3, DVec3) {
        let min = aabb.min.as_dvec3();
        let max = aabb.max.as_dvec3();
        let center = self.basis.transform_point3((max + min) * 0.5);
        let half = (max - min) * 0.5;
        let axes = self.basis;
        let extent = axes.x_axis.truncate().abs() * half.x
            + axes.y_axis.truncate().abs() * half.y
            + axes.z_axis.truncate().abs() * half.z;
        let guard = 8.0 * f64::from(f32::EPSILON) * min.abs().max(max.abs()).max_element().max(1.0);
        (center - extent - guard, center + extent + guard)
    }

    /// Adds an upstream caster to the depth interval if it overlaps the receiver footprint.
    /// The far receiver bound stays fixed, so the result is independent of iteration order.
    pub fn include_caster(&mut self, aabb: &Aabb) -> bool {
        self.include_caster_if(aabb, || Some(())).is_some()
    }

    pub(crate) fn include_caster_if<T>(
        &mut self,
        aabb: &Aabb,
        validate: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        let (min, max) = self.interval(aabb);
        if min.x > self.center.x + self.half_width
            || max.x < self.center.x - self.half_width
            || min.y > self.center.y + self.half_width
            || max.y < self.center.y - self.half_width
            || max.z < self.depth_min
        {
            return None;
        }
        let validated = validate()?;
        self.depth_max = self.depth_max.max(max.z);
        Some(validated)
    }

    /// Maps world points to light clip space with near depth zero and far depth one.
    pub fn matrix(&self) -> Mat4 {
        let h = self.half_width;
        (orthographic(
            self.center.x - h,
            self.center.x + h,
            self.center.y - h,
            self.center.y + h,
            -self.depth_max - self.texel,
            -self.depth_min + self.texel,
        ) * self.basis)
            .as_mat4()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

    #[test]
    fn shadow_projection_maps_padded_light_bounds_to_forward_depth() {
        let eye = Vec3::new(2.0, 4.0, 7.0);
        let camera = Camera::looking_at(eye, Vec3::ZERO, 1.0).unwrap();
        let light = DVec3::new(-3.0, 5.0, 4.0).normalize();
        let fit = ShadowFit::new(camera, 1.5, 20.0, light, 2048).unwrap();
        let world_from_light = fit.basis.inverse();
        let clip_from_world = fit.matrix();
        for (sign, depth, expected_depth) in [
            (-1.0, fit.depth_max + fit.texel, 0.0),
            (1.0, fit.depth_min - fit.texel, 1.0),
        ] {
            let corner = (fit.center + DVec2::splat(sign * fit.half_width)).extend(depth);
            let world = world_from_light.transform_point3(corner).as_vec3();
            let ndc = clip_from_world.project_point3(world);
            assert!(ndc.abs_diff_eq(Vec3::new(sign as f32, sign as f32, expected_depth), 1e-6));
        }
        let origin = clip_from_world.project_point3(Vec3::ZERO);
        let toward_light = clip_from_world.project_point3(light.as_vec3());
        assert!(toward_light.z < origin.z);
    }

    #[test]
    fn cascade_fits_cover_the_overlap_and_snap_in_world_space() {
        let light = DVec3::new(-3., 5., 4.).normalize();
        for z in [0.0, 65_536.0, 4_194_304.0] {
            let p = Vec3::Z * z;
            let camera = Camera::looking_at(p, p - Vec3::Z, 1.0).unwrap();
            let turned = Camera::looking_at(p, p + Vec3::new(0.1, 0.2, -1.), 1.0).unwrap();
            let moved = Camera::looking_at(p + Vec3::X, p + Vec3::X - Vec3::Z, 1.0).unwrap();
            for (start, end, resolution) in CASCADES {
                let fit = ShadowFit::slice(camera, 1.5, [start, end], light, resolution).unwrap();
                let rotated =
                    ShadowFit::slice(turned, 1.5, [start, end], light, resolution).unwrap();
                let shifted =
                    ShadowFit::slice(moved, 1.5, [start, end], light, resolution).unwrap();
                assert_eq!(fit.radius, rotated.radius);
                let cells = (shifted.center - fit.center) / fit.texel;
                assert!(cells.abs_diff_eq(cells.round(), 1e-7));
                assert!(fit.half_width >= fit.radius + 4.0 * fit.texel - 1e-12);
                for distance in [9., 11.] {
                    let h = distance / 3.0_f64.sqrt();
                    for x in [-1.5, 1.5] {
                        for y in [-1., 1.] {
                            let receiver = p.as_dvec3() + DVec3::new(x * h, y * h, -distance);
                            for upstream in [0., 120.] {
                                let caster = receiver + light * upstream;
                                let b = Aabb {
                                    min: (caster - DVec3::splat(0.025)).as_vec3(),
                                    max: (caster + DVec3::splat(0.025)).as_vec3(),
                                };
                                assert!({
                                    let mut fit = fit;
                                    fit.include_caster(&b)
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn snap_moves_by_whole_texels_and_keeps_large_coordinate_casters() {
        for origin in [0.0, 65_536.0, 4_194_304.0] {
            let eye = Vec3::Z * origin;
            let make = |x: f32| {
                let p = eye + Vec3::X * x;
                let camera = Camera::looking_at(p, p - Vec3::Z, 1.0).unwrap();
                ShadowFit::new(camera, 1.5, 20.0, DVec3::new(-3., 5., 4.), 2048).unwrap()
            };
            let mut fit = make(0.);
            for x in [0.0001, 0.5, 1.0] {
                let delta = (make(x).center - fit.center) / fit.texel;
                assert!(delta.abs_diff_eq(delta.round(), 1e-7));
            }
            let bounds = Aabb {
                min: eye - Vec3::new(0.04, 0.04, 0.11),
                max: eye + Vec3::new(0.04, 0.04, 0.11),
            };
            assert!(fit.include_caster(&bounds));
            assert!(fit.matrix().is_finite());
        }
    }
}

#[cfg(test)]
mod oracle {
    use super::*;
    use mythraan_math::glam::Vec3;

    #[test]
    fn upstream_casters_reaching_random_receivers_survive() {
        let mut state = 0x5ad092f3_u32;
        let mut sample = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from(state) / f64::from(u32::MAX)
        };
        for i in 0..if cfg!(miri) { 32 } else { 1024 } {
            let origin = match i % 3 {
                0 => 0.0,
                1 => 65_500.0,
                _ => 4_194_304.0,
            };
            let p = Vec3::new(1., 0., origin);
            let camera = Camera::looking_at(
                p,
                p + Vec3::new(sample() as f32 - 0.5, sample() as f32 - 0.5, -1.),
                1.,
            )
            .unwrap();
            let light = DVec3::new(sample() - 0.5, 0.2 + sample(), sample() - 0.5).normalize();
            let mut fit = ShadowFit::new(camera, 1.5, 20., light, 2048).unwrap();
            let d = 0.1 + 19.9 * sample();
            let y = d * (std::f64::consts::PI / 6.).tan();
            let receiver = p.as_dvec3()
                + camera.orientation().as_dquat().normalize()
                    * DVec3::new((2. * sample() - 1.) * y * 1.5, (2. * sample() - 1.) * y, -d);
            let upstream = receiver + light * (sample() * 200.);
            let bounds = Aabb {
                min: (upstream - DVec3::splat(0.025)).as_vec3(),
                max: (upstream + DVec3::splat(0.025)).as_vec3(),
            };
            assert!(fit.include_caster(&bounds));
            if origin <= 65_536.0 {
                for point in [upstream, receiver] {
                    let clip = fit.matrix().project_point3(point.as_vec3());
                    assert!(
                        clip.x.abs() <= 1.001
                            && clip.y.abs() <= 1.001
                            && (-0.001..=1.001).contains(&clip.z)
                    );
                }
            }
        }
    }
}
