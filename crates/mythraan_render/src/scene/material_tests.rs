use std::sync::Arc;

use mythraan_assets::{
    BaseColorTexture, TextureFilter, TextureRole, TextureSampler, TextureWrap, decode_texture,
};
use mythraan_ecs::World;
use mythraan_gpu::{ColorFormat, Gpu};
use mythraan_math::{aabb::Aabb, camera::Camera, glam::Vec3, transform::Transform};

use super::{Material, Mesh, SceneOptions, SceneRenderer, SceneResources, ShadowMap};

const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0,
    0, 0, 114, 182, 13, 36, 0, 0, 0, 27, 73, 68, 65, 84, 120, 156, 99, 88, 225, 160, 32, 164, 182,
    222, 221, 157, 193, 76, 108, 199, 164, 147, 243, 116, 254, 3, 0, 49, 212, 6, 166, 136, 134, 90,
    55, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const PIXELS: [[u8; 3]; 4] = [[168, 64, 32], [38, 175, 71], [54, 22, 184], [201, 158, 44]];
const FACTOR: [f32; 4] = [0.55, 0.70, 0.83, 1.0];

pub(super) fn base_color_texture(role: TextureRole) -> BaseColorTexture {
    BaseColorTexture {
        pixels: Arc::new(decode_texture(PNG, role).unwrap()),
        sampler: TextureSampler {
            wrap: [TextureWrap::Repeat, TextureWrap::MirroredRepeat],
            min_filter: TextureFilter::Nearest,
            mag_filter: TextureFilter::Nearest,
        },
    }
}

#[test]
fn textured_material_generations_preserve_the_existing_color_catalog_api() {
    let mut catalog = SceneResources::default();
    let old = catalog.insert_textured_material(
        Material { base: FACTOR },
        base_color_texture(TextureRole::Srgb),
    );
    assert_eq!(catalog.material(&old).unwrap().base, FACTOR);
    assert_eq!(catalog.remove_material(&old).unwrap().base, FACTOR);
    let replacement = catalog.insert_material(Material { base: [1.0; 4] });
    assert_eq!(old.slot(), replacement.slot());
    assert!(catalog.material(&old).is_none());
    assert_eq!(catalog.material(&replacement).unwrap().base, [1.0; 4]);
    assert!(catalog.materials().next().unwrap().1.texture.is_none());
}

pub(super) fn quad() -> Mesh {
    let vertices: [[f32; 8]; 4] = [
        [-1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, -1.0],
        [1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, -1.0],
        [1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 0.0],
        [-1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0],
    ];
    Mesh {
        vertices: vertices
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect(),
        indices: [0_u16, 3, 2, 0, 2, 1]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
        bounds: Aabb {
            min: Vec3::new(-1.0, -1.0, 0.0),
            max: Vec3::new(1.0, 1.0, 0.0),
        },
    }
}

fn expected_pixel(texel: usize, visibility: f32) -> [u8; 4] {
    let linear = PIXELS[texel].map(|channel| {
        let srgb = f32::from(channel) / 255.0;
        if srgb <= 0.040_45 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    });
    let [[x, y, z, ambient], [r, g, b, intensity]] = crate::cube_lighting::light_uniforms();
    let lit = crate::cube_lighting::lambert(
        Vec3::from_array(linear) * Vec3::new(FACTOR[0], FACTOR[1], FACTOR[2]),
        Vec3::Z,
        Vec3::new(x, y, z),
        Vec3::new(r, g, b),
        ambient,
        intensity * visibility,
    );
    let [r, g, b] = lit.to_array().map(|value| {
        let srgb = if value <= 0.003_130_8 {
            value * 12.92
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (srgb * 255.0).round() as u8
    });
    [r, g, b, 255]
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn textured_scene_matches_srgb_material_samples() {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let extent = [64; 2];
        let target = gpu.create_readback_target(extent).await.unwrap();
        let mut catalog = SceneResources::default();
        let mesh = catalog.insert_mesh(quad());
        let occluder = catalog.insert_mesh(Mesh::unit_cube());
        let occluder_material = catalog.insert_material(Material { base: [1.0; 4] });
        let material = catalog.insert_textured_material(
            Material { base: FACTOR },
            base_color_texture(TextureRole::Srgb),
        );
        let mut scene = SceneRenderer::new(&mut gpu, catalog, ColorFormat::Rgba8Srgb)
            .await
            .unwrap();
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, mesh).unwrap();
        world.insert(entity, material).unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        world.propagate_transforms().unwrap();
        let camera = Camera::looking_at(Vec3::Z * 2.5, Vec3::ZERO, 1.0).unwrap();

        for shadows in [ShadowMap::Off, ShadowMap::Map1024] {
            if shadows != ShadowMap::Off {
                scene
                    .configure_shadows(&mut gpu, shadows, 8.0)
                    .await
                    .unwrap();
            }
            let (pixels, stats) = scene
                .capture(
                    &mut gpu,
                    &target,
                    &world,
                    extent,
                    camera,
                    SceneOptions::default(),
                )
                .await
                .unwrap();
            assert_eq!(stats.visible, 1);
            for (x, y, texel) in [(20, 20, 2), (44, 20, 3), (20, 44, 0), (44, 44, 1)] {
                let offset = (y * 64 + x) * 4;
                let actual = &pixels[offset..offset + 4];
                let expected = expected_pixel(texel, 1.0);
                assert!(
                    actual
                        .iter()
                        .zip(expected)
                        .all(|(&a, b)| a.abs_diff(b) <= 2),
                    "{shadows:?} ({x}, {y}): expected {expected:?}, got {actual:?}"
                );
            }
        }

        // Center a caster upstream along the light ray through the upper-right sample.
        let caster = world.spawn().unwrap();
        world.insert(caster, occluder).unwrap();
        world.insert(caster, occluder_material).unwrap();
        world
            .insert(
                caster,
                Transform {
                    translation: Vec3::new(0.11, 1.27, 0.60),
                    scale: Vec3::splat(0.35),
                    ..Transform::IDENTITY
                },
            )
            .unwrap();
        world.propagate_transforms().unwrap();
        let (pixels, _) = scene
            .capture(
                &mut gpu,
                &target,
                &world,
                extent,
                camera,
                SceneOptions::default(),
            )
            .await
            .unwrap();
        let offset = (20 * 64 + 44) * 4;
        let actual = &pixels[offset..offset + 4];
        let expected = expected_pixel(3, 0.0);
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(&a, b)| a.abs_diff(b) <= 2),
            "shadowed texture: expected {expected:?}, got {actual:?}"
        );
    });
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn textured_materials_share_uploads_and_release_gpu_resources() {
    use super::gpu_data::SceneGpu;
    use mythraan_gpu::GpuError;

    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let baseline = gpu.live_resource_count().unwrap();
        let mut catalog = SceneResources::default();
        let image = base_color_texture(TextureRole::Srgb);

        let _ = catalog.insert_textured_material(
            Material { base: FACTOR },
            BaseColorTexture {
                pixels: Arc::clone(&image.pixels),
                sampler: image.sampler,
            },
        );
        let _ = catalog.insert_textured_material(
            Material { base: [1.0; 4] },
            BaseColorTexture {
                pixels: image.pixels,
                sampler: TextureSampler::default(),
            },
        );
        let _ = catalog.insert_material(Material { base: [1.0; 4] });

        let uploaded = SceneGpu::new(&mut gpu, &catalog, ColorFormat::Rgba8Srgb)
            .await
            .unwrap();
        assert_eq!(
            uploaded.material_images,
            [
                ([1; 2], ColorFormat::Rgba8),
                ([2; 2], ColorFormat::Rgba8Srgb),
                ([1; 2], ColorFormat::Rgba8Srgb),
            ]
        );
        assert!(gpu.live_resource_count().unwrap() > baseline);
        drop(uploaded);
        gpu.wait_idle().unwrap();
        assert_eq!(gpu.live_resource_count().unwrap(), baseline);

        let _ = catalog.insert_textured_material(
            Material { base: [1.0; 4] },
            base_color_texture(TextureRole::Linear),
        );
        assert!(matches!(
            SceneGpu::new(&mut gpu, &catalog, ColorFormat::Rgba8Srgb).await,
            Err(GpuError::InvalidDescriptor("base color image must be sRGB"))
        ));
        gpu.wait_idle().unwrap();
        assert_eq!(gpu.live_resource_count().unwrap(), baseline);
    });
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn pbr_packed_samples_match_linear_scalar_controls_with_and_without_shadows() {
    use mythraan_assets::{MetallicRoughness, MetallicRoughnessTexture};

    use super::draw::model_upload::{ModelPart, PbrModelPart};

    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let extent = [64; 2];
        let target = gpu.create_readback_target(extent).await.unwrap();
        let mut scene =
            SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                .await
                .unwrap();
        let image = base_color_texture(TextureRole::Linear);
        let make_part = |metallic, roughness, texture| PbrModelPart {
            base: ModelPart {
                mesh: quad(),
                material: Material { base: FACTOR },
                base_color_texture: None,
            },
            surface: MetallicRoughness {
                metallic,
                roughness,
                texture,
            },
        };
        let g = f32::from(PIXELS[2][1]) / 255.0;
        let b = f32::from(PIXELS[2][2]) / 255.0;
        let [
            (mesh, mapped),
            (_, expected),
            (_, swapped),
            (_, srgb),
            (_, unit),
        ] = scene
            .register_pbr_model(
                &mut gpu,
                vec![
                    make_part(
                        0.8,
                        0.75,
                        Some(MetallicRoughnessTexture {
                            pixels: image.pixels,
                            sampler: image.sampler,
                        }),
                    ),
                    make_part(b * 0.8, g * 0.75, None),
                    make_part(g * 0.8, b * 0.75, None),
                    make_part(srgb_to_linear(b) * 0.8, srgb_to_linear(g) * 0.75, None),
                    make_part(b, g, None),
                ],
            )
            .await
            .unwrap()
            .try_into()
            .unwrap_or_else(|_| panic!("expected five material bindings"));
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, mesh).unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        world.propagate_transforms().unwrap();
        let camera = Camera::looking_at(Vec3::new(0., 0., 3.), Vec3::ZERO, 1.).unwrap();
        let offset = (20 * 64 + 20) * 4;
        for shadows in [ShadowMap::Off, ShadowMap::Map1024] {
            scene
                .configure_shadows(&mut gpu, shadows, 8.0)
                .await
                .unwrap();
            let mut samples = Vec::new();
            for material in [&mapped, &expected, &swapped, &srgb, &unit] {
                world.insert(entity, material.clone()).unwrap();
                let (pixels, stats) = scene
                    .capture(
                        &mut gpu,
                        &target,
                        &world,
                        extent,
                        camera,
                        SceneOptions::default(),
                    )
                    .await
                    .unwrap();
                assert_eq!(stats.visible, 1);
                samples.push(<[u8; 4]>::try_from(&pixels[offset..offset + 4]).unwrap());
            }
            assert_eq!(samples[0], samples[1]);
            let edge = 3.0 * 30.0_f32.to_radians().tan();
            let xy = (20.5 / 32.0 - 1.0) * edge;
            let expected = expected_pbr_pixel(Vec3::new(-xy, xy, 3.0), b * 0.8, g * 0.75);
            assert!(
                samples[0]
                    .into_iter()
                    .zip(expected)
                    .all(|(gpu, cpu)| gpu.abs_diff(cpu) <= 2),
                "{shadows:?}: GPU {:?}, CPU {expected:?}",
                samples[0]
            );
            assert!(
                samples[2..].iter().all(|control| *control != samples[0]),
                "{samples:?}"
            );
        }
    });
}

fn expected_pbr_pixel(view: Vec3, metallic: f32, roughness: f32) -> [u8; 4] {
    let [[x, y, z, ambient], [r, g, b, intensity]] = crate::cube_lighting::light_uniforms();
    let base = Vec3::from_array([FACTOR[0], FACTOR[1], FACTOR[2]]);
    let rgb = pbr_reference(base, Vec3::new(x, y, z), view, metallic, roughness, 0.0)
        * Vec3::new(r, g, b)
        * intensity
        + base * ((1.0 - metallic) * ambient);
    let [r, g, b] = rgb.to_array().map(|value| {
        let srgb = if value <= 0.003_130_8 {
            12.92 * value
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (srgb * 255.0).round() as u8
    });
    [r, g, b, 255]
}

// Reference for a Z-facing surface with unit incident light. The fixture's
// light color and intensity are applied to the direct response only.
fn pbr_reference(
    base: Vec3,
    light: Vec3,
    to_eye: Vec3,
    metallic: f32,
    roughness: f32,
    ambient: f32,
) -> Vec3 {
    let fill = base * ((1.0 - metallic) * ambient);
    let Some(view) = to_eye.try_normalize() else {
        return fill;
    };
    let Some(half) = (light + view).try_normalize() else {
        return fill;
    };
    if light.z <= 0.0 || view.z <= 0.0 {
        return fill;
    }
    let alpha2 = roughness.max(0.09).powi(4);
    let d = alpha2 / (std::f32::consts::PI * (1.0 - (1.0 - alpha2) * half.z.powi(2)).powi(2));
    let projected_area = |n: f32| (n.powi(2) + alpha2 * (1.0 - n.powi(2))).sqrt();
    let g = 0.5 / (light.z * projected_area(view.z) + view.z * projected_area(light.z)).max(1e-5);
    let f0 = Vec3::splat(0.04).lerp(base, metallic);
    let f = f0.lerp(Vec3::ONE, (1.0 - view.dot(half).clamp(0.0, 1.0)).powi(5));
    let lambert = base * ((1.0 - metallic) / std::f32::consts::PI);
    fill + ((Vec3::ONE - f) * lambert + d * g * f) * light.z
}

#[test]
fn pbr_reference_distinguishes_metal_and_roughness_and_is_finite_at_grazing_angles() {
    let base = Vec3::splat(0.55);
    let reference =
        |light, eye, metal, roughness| pbr_reference(base, light, eye, metal, roughness, 0.12);
    assert_eq!(reference(-Vec3::Z, Vec3::Z, 1.0, 0.3), Vec3::ZERO);
    assert_eq!(reference(-Vec3::Z, Vec3::Z, 0.0, 0.3), base * 0.12);
    assert!(reference(Vec3::Z, Vec3::Z, 1.0, 0.2).x > reference(Vec3::Z, Vec3::Z, 1.0, 0.7).x);
    let off_normal = Vec3::new(0.6, 0.0, 0.8);
    assert!(
        reference(Vec3::Z, off_normal, 1.0, 0.7).x > reference(Vec3::Z, off_normal, 1.0, 0.2).x
    );
    let grazing = Vec3::new(1.0, 0.0, 1e-5).normalize();
    assert!(reference(grazing, grazing, 1.0, 0.0).is_finite());
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}
