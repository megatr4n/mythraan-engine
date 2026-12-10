use std::sync::Arc;

use mythraan_assets::MetallicRoughness;
use mythraan_math::transform::Transform;

use super::*;
use crate::scene::{
    EnvironmentGpu, Material, ModelPart, PbrModelPart, ShadowMap, fog, material_tests::quad,
};

const HORIZON_SRGB: [u8; 3] = [124, 132, 141];
const SURFACE: [f32; 4] = [0.72, 0.26, 0.05, 1.0];
const EYE: Vec3 = Vec3::new(0.0, 3.0, 0.0);

fn pixel(pixels: &[u8], edge: usize, x: usize, y: usize) -> [u8; 3] {
    let offset = 4 * (y * edge + x);
    pixels[offset..offset + 3].try_into().unwrap()
}

fn decode_srgb(pixel: [u8; 3]) -> Vec3 {
    Vec3::from_array(pixel.map(|channel| {
        let encoded = f32::from(channel) / 255.0;
        if encoded <= 0.04045 {
            encoded / 12.92
        } else {
            ((encoded + 0.055) / 1.055).powf(2.4)
        }
    }))
}

fn assert_pixel(actual: [u8; 3], expected_linear: Vec3) {
    let expected = expected_linear.to_array().map(|channel| {
        let encoded = if channel <= 0.0031308 {
            12.92 * channel
        } else {
            1.055 * channel.powf(1.0 / 2.4) - 0.055
        };
        (255.0 * encoded).round() as u8
    });
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 2),
        "actual {actual:?}, expected {expected:?}"
    );
}

fn surface_transform(distance: f32) -> Transform {
    Transform {
        translation: EYE - distance * Vec3::Z,
        scale: Vec3::splat(distance * 0.12),
        ..Transform::IDENTITY
    }
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn distance_fog_matches_legacy_and_ibl_surfaces_and_preserves_near_occlusion()
-> Result<(), GpuError> {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let mut resources = SceneResources::default();
        let mesh = resources.insert_mesh(quad());
        let legacy = resources.insert_material(Material { base: SURFACE });
        let mut scene = SceneRenderer::new(&mut gpu, resources, ColorFormat::Rgba8Srgb).await?;
        let environment = Arc::new(EnvironmentGpu::studio(&mut gpu).await?);
        scene
            .enable_ibl_shadows(&mut gpu, environment, 16.0)
            .await?;
        scene.set_editor_daylight(Vec3::new(0.0, 1.0, -1.0))?;

        let parts = scene
            .register_pbr_model(
                &mut gpu,
                vec![PbrModelPart {
                    base: ModelPart {
                        mesh: quad(),
                        material: Material { base: SURFACE },
                        base_color_texture: None,
                    },
                    surface: MetallicRoughness {
                        metallic: 0.45,
                        roughness: 0.55,
                        texture: None,
                    },
                }],
            )
            .await
            .expect("upload opaque glTF fixture");
        let target = gpu.create_readback_target([65; 2]).await?;
        let camera = Camera::looking_at(EYE, EYE - Vec3::Z, 1.0).unwrap();
        let horizon = decode_srgb(HORIZON_SRGB);

        for (pbr, (mesh, material)) in [(false, (mesh, legacy)), (true, parts[0].clone())] {
            let mut world = World::new();
            let actor = world.spawn().unwrap();
            world.insert(actor, mesh.clone()).unwrap();
            world.insert(actor, material.clone()).unwrap();
            let mut near = [0; 3];
            for distance in [8.0, 32.0, 52.0] {
                let transform = surface_transform(distance);
                world.insert(actor, transform).unwrap();
                world.propagate_transforms().unwrap();
                scene.set_distance_fog(false);
                let (clear, stats) = scene
                    .capture(
                        &mut gpu,
                        &target,
                        &world,
                        [65; 2],
                        camera,
                        SceneOptions::default(),
                    )
                    .await?;
                assert_eq!(stats.visible, 1);
                let clear = pixel(&clear, 65, 32, 32);
                let lit = if pbr {
                    decode_srgb(clear)
                } else {
                    let light =
                        Vec3::new(SURFACE[0], SURFACE[1], SURFACE[2]) * scene.lighting[0][3];
                    assert_pixel(clear, light);
                    light
                };
                scene.set_distance_fog(true);
                let (fogged, _) = scene
                    .capture(
                        &mut gpu,
                        &target,
                        &world,
                        [65; 2],
                        camera,
                        SceneOptions::default(),
                    )
                    .await?;
                let fogged = pixel(&fogged, 65, 32, 32);
                assert_pixel(
                    fogged,
                    fog::reference(lit, horizon, EYE, transform.translation, true),
                );
                if distance == 8.0 {
                    assert_eq!(fogged, clear);
                    near = clear;
                } else {
                    assert_ne!(fogged, clear);
                }
            }

            let front = world.spawn().unwrap();
            world.insert(front, mesh).unwrap();
            world.insert(front, material).unwrap();
            world.insert(front, surface_transform(8.0)).unwrap();
            world.propagate_transforms().unwrap();
            let (occluded, stats) = scene
                .capture(
                    &mut gpu,
                    &target,
                    &world,
                    [65; 2],
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            assert_eq!(stats.visible, 2);
            assert_eq!(pixel(&occluded, 65, 32, 32), near);
        }

        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn distance_fog_matches_viewport_ground_and_preserves_sky_and_axes() -> Result<(), GpuError> {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let extent = [129; 2];
        let target = gpu.create_readback_target(extent).await?;
        let mut scene =
            SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb).await?;
        scene
            .configure_shadows(&mut gpu, ShadowMap::Map1024, 16.0)
            .await?;
        scene.enable_editor_layout_preview(&mut gpu).await?;
        scene.toggle_editor_grid();
        let world = World::new();
        let camera = Camera::looking_at(EYE, EYE - Vec3::Z, 1.0).unwrap();
        let (clear, _) = scene
            .capture(
                &mut gpu,
                &target,
                &world,
                extent,
                camera,
                SceneOptions::default(),
            )
            .await?;
        scene.set_distance_fog(true);
        let (fogged, _) = scene
            .capture(
                &mut gpu,
                &target,
                &world,
                extent,
                camera,
                SceneOptions::default(),
            )
            .await?;
        let horizon = decode_srgb(HORIZON_SRGB);
        for row in [73, 79] {
            let ndc = 1.0 - 2.0 * (row as f32 + 0.5) / 129.0;
            let forward = -EYE.y / (ndc / scene_projection(extent).unwrap().y_axis.y);
            let ground = Vec3::new(0.0, 0.0, -forward);
            let clear = pixel(&clear, 129, 64, row);
            let fogged = pixel(&fogged, 129, 64, row);
            // The ground-to-sky fade uses the same horizon color, so the
            // reference can start with the already blended off pixel.
            let expected = fog::reference(decode_srgb(clear), horizon, EYE, ground, true);
            assert_pixel(fogged, expected);
            assert_ne!(fogged, clear, "ground pixel at row {row}");
        }
        assert_pixel(pixel(&fogged, 129, 64, 65), horizon);
        for (x, y) in [(64, 10), (64, 65), (40, 89), (34, 89)] {
            assert_eq!(pixel(&clear, 129, x, y), pixel(&fogged, 129, x, y));
        }
        Ok(())
    })
}
