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

fn quad() -> Mesh {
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
        assert_eq!(uploaded.material_images, [[2, 2], [1; 2]]);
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
