use std::sync::Arc;

use mythraan_assets::TextureRole;
use mythraan_ecs::World;
use mythraan_gpu::{ColorFormat, TextureHandle};
use mythraan_math::{camera::Camera, glam::Vec3, transform::Transform};

use super::*;
use crate::scene::{SceneOptions, SceneResources, ShadowMap, material_tests::base_color_texture};

const SIZE: [u32; 2] = [64; 2];
const COLOR: ColorFormat = ColorFormat::Rgba8Srgb;

fn parts(count: usize) -> Vec<ModelPart> {
    let image = base_color_texture(TextureRole::Srgb);
    (0..count)
        .map(|part| ModelPart {
            mesh: Mesh::unit_cube(),
            material: Material {
                base: if part == 0 {
                    [0.8, 0.3, 0.2, 1.0]
                } else {
                    [1.0; 4]
                },
            },
            base_color_texture: (part != 0).then(|| BaseColorTexture {
                pixels: Arc::clone(&image.pixels),
                sampler: image.sampler,
            }),
        })
        .collect()
}

fn add_instance(world: &mut World, (mesh, material): (MeshRef, MaterialRef), x: f32) {
    let entity = world.spawn().unwrap();
    world.insert(entity, mesh).unwrap();
    world.insert(entity, material).unwrap();
    world
        .insert(
            entity,
            Transform {
                translation: Vec3::X * x,
                ..Transform::IDENTITY
            },
        )
        .unwrap();
    world.propagate_transforms().unwrap();
}

fn baseline() -> (SceneResources, World) {
    let mut resources = SceneResources::default();
    let mesh = resources.insert_mesh(Mesh::unit_cube());
    let material = resources.insert_material(Material {
        base: [0.5, 0.5, 0.5, 1.0],
    });
    let mut world = World::new();
    add_instance(&mut world, (mesh, material), 0.0);
    (resources, world)
}

async fn shadowed_scene(gpu: &mut Gpu, resources: SceneResources) -> SceneRenderer {
    let mut scene = SceneRenderer::new(gpu, resources, COLOR).await.unwrap();
    scene
        .configure_shadows(gpu, ShadowMap::Map1024, 10.0)
        .await
        .unwrap();
    scene
}

async fn capture(
    scene: &mut SceneRenderer,
    gpu: &mut Gpu,
    target: &TextureHandle,
    world: &World,
) -> Vec<u8> {
    let camera = Camera::looking_at(Vec3::new(1.0, 2.4, 6.0), Vec3::ZERO, 1.0).unwrap();
    scene
        .capture(gpu, target, world, SIZE, camera, SceneOptions::default())
        .await
        .unwrap()
        .0
}

fn counts(gpu: &Gpu) -> (usize, usize) {
    (
        gpu.live_resource_count().unwrap(),
        gpu.retired_resource_count().unwrap(),
    )
}

async fn reject(
    scene: &mut SceneRenderer,
    gpu: &mut Gpu,
    target: &TextureHandle,
    world: &World,
    failure: ModelUploadStage,
) {
    let before = capture(scene, gpu, target, world).await;
    gpu.wait_idle().unwrap();
    let counts_before = counts(gpu);
    let depth = scene.graph.as_ref().unwrap().depth.clone();
    let catalog_sizes = (
        scene.resources.meshes().count(),
        scene.resources.materials().count(),
    );
    let gpu_sizes = (
        scene.gpu_data.meshes.len(),
        scene.gpu_data.materials.len(),
        scene.gpu_data.material_images.len(),
    );
    let mut reached = Vec::new();
    let result = scene
        .register_model_checked(gpu, parts(3), |stage| {
            reached.push(stage);
            if stage == failure {
                Err(GpuError::InvalidDescriptor("injected model failure"))
            } else {
                Ok(())
            }
        })
        .await;
    assert!(
        matches!(result, Err((stage, GpuError::InvalidDescriptor("injected model failure"))) if stage == failure)
    );
    assert_eq!(reached.last(), Some(&failure));
    assert_eq!(reached.first(), Some(&ModelUploadStage::Mesh(1)));
    gpu.wait_idle().unwrap();
    assert_eq!(
        (
            counts(gpu),
            scene.resources.meshes().count(),
            scene.resources.materials().count()
        ),
        (counts_before, catalog_sizes.0, catalog_sizes.1),
        "rollback at {failure:?} must leave CPU and GPU resource counts unchanged after wait_idle"
    );
    assert_eq!(scene.graph.as_ref().unwrap().depth, depth);
    assert_eq!(
        (
            scene.gpu_data.meshes.len(),
            scene.gpu_data.materials.len(),
            scene.gpu_data.material_images.len()
        ),
        gpu_sizes
    );
    assert_eq!(capture(scene, gpu, target, world).await, before);
}

fn test_rollback(stage: ModelUploadStage) {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let target = gpu.create_readback_target(SIZE).await.unwrap();
        let (resources, world) = baseline();
        let mut scene = shadowed_scene(&mut gpu, resources).await;
        reject(&mut scene, &mut gpu, &target, &world, stage).await;
    });
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_rolls_back_second_mesh() {
    test_rollback(ModelUploadStage::Mesh(2));
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_rolls_back_last_mesh() {
    test_rollback(ModelUploadStage::Mesh(3));
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_rolls_back_material() {
    test_rollback(ModelUploadStage::Material(2));
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_rolls_back_rejected_graph() {
    test_rollback(ModelUploadStage::Graph);
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_renders_solid_and_textured_parts_after_retry() {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let target = gpu.create_readback_target(SIZE).await.unwrap();
        let device_baseline = counts(&gpu);
        let (resources, mut world) = baseline();
        let mut scene = shadowed_scene(&mut gpu, resources).await;
        reject(
            &mut scene,
            &mut gpu,
            &target,
            &world,
            ModelUploadStage::Material(2),
        )
        .await;

        let first = scene
            .register_model_checked(&mut gpu, parts(2), |_| Ok(()))
            .await
            .unwrap();
        let second = scene
            .register_model_checked(&mut gpu, parts(2), |_| Ok(()))
            .await
            .unwrap();
        assert_eq!((first.len(), second.len()), (2, 2));
        for (old, new) in first.iter().zip(second) {
            assert_ne!(old.0.slot(), new.0.slot());
            assert_ne!(old.1.slot(), new.1.slot());
        }
        for (index, pair) in first.into_iter().enumerate() {
            add_instance(&mut world, pair, [-1.5, 1.5][index]);
        }
        let (mut reference_resources, mut reference_world) = baseline();
        for (index, part) in parts(2).into_iter().enumerate() {
            let mesh = reference_resources.insert_mesh(part.mesh);
            let material = match part.base_color_texture {
                Some(texture) => {
                    reference_resources.insert_textured_material(part.material, texture)
                }
                None => reference_resources.insert_material(part.material),
            };
            add_instance(&mut reference_world, (mesh, material), [-1.5, 1.5][index]);
        }
        let mut reference = shadowed_scene(&mut gpu, reference_resources).await;
        assert_eq!(
            capture(&mut scene, &mut gpu, &target, &world).await,
            capture(&mut reference, &mut gpu, &target, &reference_world).await
        );
        drop((scene, reference));
        gpu.wait_idle().unwrap();
        assert_eq!(counts(&gpu), device_baseline);
    });
}
