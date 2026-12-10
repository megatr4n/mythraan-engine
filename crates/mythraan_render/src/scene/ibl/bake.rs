use std::{
    f32::consts::{PI, TAU},
    sync::OnceLock,
};

use mythraan_math::glam::Vec3;

pub(in crate::scene) const CUBE_EDGE: usize = 64;
pub(in crate::scene) const CUBE_MIPS: u32 = CUBE_EDGE.ilog2() + 1;
pub(in crate::scene) const LUT_EDGE: usize = 64;

pub(in crate::scene) struct Bake {
    pub cube: Vec<u8>,
    pub lut: Vec<u8>,
    // Irradiance divided by PI, in real SH order (l = 0, 1, 2).
    pub sh: [Vec3; 9],
}

pub(in crate::scene) fn studio_bake() -> &'static Bake {
    static BAKE: OnceLock<Bake> = OnceLock::new();
    BAKE.get_or_init(|| bake(CUBE_EDGE, 4096, 128))
}

fn radiance(direction: Vec3) -> Vec3 {
    let linear = |color: Vec3| ((color / 255.0 + 0.055) / 1.055).powf(2.4);
    let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
    let horizon = linear(Vec3::new(124.0, 132.0, 141.0));
    if direction.y >= 0.0 {
        horizon.lerp(
            linear(Vec3::new(58.0, 68.0, 80.0)),
            smooth((direction.y / 0.36).min(1.0)),
        )
    } else {
        horizon.lerp(linear(Vec3::splat(74.0)), smooth(-direction.y))
    }
}

fn bake(edge: usize, diffuse_samples: u32, specular_samples: u32) -> Bake {
    let mips = edge.ilog2() + 1;
    let mut cube = Vec::new();
    for mip in 0..mips {
        let width = edge >> mip;
        let roughness = mip_roughness(mip, mips);
        let coordinate = |i| 2.0 * texel_center(i, width) - 1.0;
        for face in 0..6 {
            for y in 0..width {
                for x in 0..width {
                    let normal = cube_direction(face, coordinate(x), coordinate(y));
                    let color = if mip == 0 {
                        radiance(normal)
                    } else {
                        prefilter(normal, roughness, specular_samples)
                    };
                    cube.extend(color.to_array().map(unorm));
                    cube.push(255);
                }
            }
        }
    }

    let mut lut = Vec::with_capacity(LUT_EDGE * LUT_EDGE * 4);
    for y in 0..LUT_EDGE {
        for x in 0..LUT_EDGE {
            let [scale, bias] = integrate_brdf(
                texel_center(x, LUT_EDGE),
                texel_center(y, LUT_EDGE),
                specular_samples,
            );
            lut.extend([unorm(scale), unorm(bias), 0, 255]);
        }
    }
    Bake {
        cube,
        lut,
        sh: diffuse_sh(radiance, diffuse_samples),
    }
}

fn texel_center(index: usize, size: usize) -> f32 {
    (index as f32 + 0.5) / size as f32
}

fn unorm(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn mip_roughness(mip: u32, count: u32) -> f32 {
    mip as f32 / count.saturating_sub(1).max(1) as f32
}

fn cube_direction(face: usize, u: f32, v: f32) -> Vec3 {
    const FACES: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::NEG_Y),
        (Vec3::Y, Vec3::X, Vec3::Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::Z, Vec3::X, Vec3::NEG_Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::NEG_Y),
    ];
    let (center, right, down) = FACES[face];
    (center + u * right + v * down).normalize()
}

fn sample(index: u32, count: u32) -> (f32, f32) {
    (
        (index as f32 + 0.5) / count as f32,
        index.reverse_bits() as f32 / 4294967296.0,
    )
}

fn sh_basis(Vec3 { x, y, z }: Vec3) -> [f32; 9] {
    [
        0.282095,
        0.488603 * y,
        0.488603 * z,
        0.488603 * x,
        1.092548 * x * y,
        1.092548 * y * z,
        0.315392 * (3.0 * z * z - 1.0),
        1.092548 * x * z,
        0.546274 * (x * x - y * y),
    ]
}

fn diffuse_sh(environment: impl Fn(Vec3) -> Vec3, count: u32) -> [Vec3; 9] {
    let mut result = [Vec3::ZERO; 9];
    let cosine_bands = [
        1.0,
        2.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        0.25,
        0.25,
        0.25,
        0.25,
        0.25,
    ];
    for index in 0..count {
        let (a, b) = sample(index, count);
        let y = 1.0 - 2.0 * a;
        let radius = (1.0 - y * y).sqrt();
        let (sin, cos) = (TAU * b).sin_cos();
        let direction = Vec3::new(radius * cos, y, radius * sin);
        let color = environment(direction);
        for (coefficient, basis) in result.iter_mut().zip(sh_basis(direction)) {
            *coefficient += basis * color;
        }
    }
    let solid_angle = 4.0 * PI / count as f32;
    for (coefficient, band) in result.iter_mut().zip(cosine_bands) {
        *coefficient *= solid_angle * band;
    }
    result
}

fn ggx_half(index: u32, count: u32, roughness: f32) -> Vec3 {
    let (a, b) = sample(index, count);
    let alpha2 = roughness.powi(4);
    let cos_theta = ((1.0 - a) / ((1.0 - a) + alpha2 * a)).sqrt();
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let (sin, cos) = (TAU * b).sin_cos();
    Vec3::new(cos * sin_theta, sin * sin_theta, cos_theta)
}

fn prefilter(normal: Vec3, roughness: f32, count: u32) -> Vec3 {
    let axis = if normal.z.abs() < 0.999 {
        Vec3::Z
    } else {
        Vec3::X
    };
    let tangent = axis.cross(normal).normalize();
    let bitangent = normal.cross(tangent);
    let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
    for index in 0..count {
        let half = ggx_half(index, count, roughness);
        let world_half = half.x * tangent + half.y * bitangent + half.z * normal;
        let light = 2.0 * half.z * world_half - normal;
        let nl = normal.dot(light).max(0.0);
        sum += nl * radiance(light);
        weight += nl;
    }
    sum / weight
}

fn integrate_brdf(nv: f32, roughness: f32, count: u32) -> [f32; 2] {
    let view = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
    let alpha2 = roughness.powi(4);
    let (mut scale, mut bias) = (0.0, 0.0);
    for index in 0..count {
        let half = ggx_half(index, count, roughness);
        let vh = view.dot(half).max(0.0);
        let nl = 2.0 * vh * half.z - nv;
        if nl > 0.0 {
            let masked_view = nl * (nv * nv * (1.0 - alpha2) + alpha2).sqrt();
            let masked_light = nv * (nl * nl * (1.0 - alpha2) + alpha2).sqrt();
            let weight = 2.0 * nl * vh / (half.z * (masked_view + masked_light).max(1e-6));
            let fresnel = (1.0 - vh).powi(5);
            scale += (1.0 - fresnel) * weight;
            bias += fresnel * weight;
        }
    }
    [scale, bias].map(|value| (value / count as f32).clamp(0.0, 1.0))
}

#[cfg(test)]
#[path = "bake_tests.rs"]
mod tests;
