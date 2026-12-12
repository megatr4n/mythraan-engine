use std::sync::Arc;

use mythraan_assets::TextureRole;
use mythraan_ecs::{Entity, World};
use mythraan_gpu::{ColorFormat, TextureHandle};
use mythraan_math::{camera::Camera, glam::Vec3, transform::Transform};

use super::*;
use crate::graph::{Access, Desc, Format, TextureUse};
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

fn add_instance(world: &mut World, (mesh, material): (MeshRef, MaterialRef), x: f32) -> Entity {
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
    entity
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

#[test]
#[ignore = "requires a native Metal adapter"]
fn editing_one_mesh_preserves_the_graph_on_failure_and_retires_old_buffers() {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let target = gpu.create_readback_target(SIZE).await.unwrap();
        let (resources, world) = baseline();
        let reference = world.query::<&MeshRef>().next().unwrap().1.clone();
        let mut scene = shadowed_scene(&mut gpu, resources).await;
        let original = capture(&mut scene, &mut gpu, &target, &world).await;
        gpu.wait_idle().unwrap();
        let live = counts(&gpu);
        let slot = reference.slot();
        let previous = scene.gpu_data.meshes[slot]
            .as_ref()
            .unwrap()
            .vertices
            .clone();
        let mut replacement = Mesh::unit_cube();
        replacement.bounds.max.y *= 2.0;
        assert!(
            scene
                .edit_mesh_checked(&mut gpu, &reference, Some(replacement), || Err(
                    GpuError::InvalidDescriptor("injected mesh graph failure")
                ))
                .await
                .is_err()
        );
        assert_eq!(scene.resources.mesh(&reference).unwrap().bounds.max.y, 0.5);
        assert_eq!(
            capture(&mut scene, &mut gpu, &target, &world).await,
            original
        );
        gpu.wait_idle().unwrap();
        assert_eq!(counts(&gpu), live);

        for height in [0.55, 0.65, 0.70] {
            let mut replacement = Mesh::unit_cube();
            replacement.bounds.max.y = height;
            scene
                .edit_mesh_checked(&mut gpu, &reference, Some(replacement), || Ok(()))
                .await
                .unwrap();
            assert_eq!(
                scene.resources.mesh(&reference).unwrap().bounds.max.y,
                height
            );
            gpu.wait_idle().unwrap();
            assert_eq!(counts(&gpu), live);
        }
        assert!(matches!(
            gpu.destroy_buffer(&previous),
            Err(GpuError::InvalidHandle(_))
        ));
        scene
            .edit_mesh_checked(&mut gpu, &reference, None, || Ok(()))
            .await
            .unwrap();
        gpu.wait_idle().unwrap();
        assert!(scene.resources.mesh(&reference).is_none());
        assert!(scene.gpu_data.meshes[slot].is_none());
        assert_eq!(counts(&gpu), (live.0 - 2, 0));
    });
}

fn sampled_images(graph: &SceneGraph) -> Vec<[u32; 2]> {
    let mut extents = Vec::new();
    graph
        .plan
        .visit::<()>(|index, pass| {
            for &access in &pass.reads {
                let resource = graph.plan.resource_at(access, index).unwrap();
                if resource.name == "base color image" {
                    let Desc::Texture(desc) = resource.desc else {
                        panic!("base color must describe a texture");
                    };
                    assert_eq!(pass.name, "instanced opaque scene");
                    assert!(matches!(access, Access::Texture(_, TextureUse::SAMPLED)));
                    assert_eq!(desc.format, Format::Color(COLOR));
                    extents.push(desc.dimensions(graph.size));
                }
            }
            Ok(())
        })
        .unwrap();
    extents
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
fn pbr_failed_packed_material_upload_retires_the_whole_candidate() {
    use mythraan_assets::{MetallicRoughness, MetallicRoughnessTexture};

    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let target = gpu.create_readback_target(SIZE).await.unwrap();
        let (resources, world) = baseline();
        let mut scene = shadowed_scene(&mut gpu, resources).await;
        let before = capture(&mut scene, &mut gpu, &target, &world).await;
        gpu.wait_idle().unwrap();
        let before_counts = counts(&gpu);
        let packed = base_color_texture(TextureRole::Linear);
        let mut candidate: Vec<_> = parts(2)
            .into_iter()
            .map(|part| UploadPart::new(part, None))
            .collect();
        candidate[1].material.surface = Some(MetallicRoughness {
            metallic: 0.7,
            roughness: 0.4,
            texture: Some(MetallicRoughnessTexture {
                pixels: packed.pixels,
                sampler: packed.sampler,
            }),
        });
        let result = scene
            .register_batch(&mut gpu, candidate, |stage| {
                if stage == ModelUploadStage::Material(2) {
                    return Err(GpuError::InvalidDescriptor("injected packed-map failure"));
                }
                Ok(())
            })
            .await;
        assert!(matches!(
            result,
            Err((
                ModelUploadStage::Material(2),
                GpuError::InvalidDescriptor("injected packed-map failure"),
            ))
        ));
        gpu.wait_idle().unwrap();
        assert_eq!(counts(&gpu), before_counts);
        assert_eq!(capture(&mut scene, &mut gpu, &target, &world).await, before);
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

        let old_depth = scene.graph.as_ref().unwrap().depth.clone();
        let first = scene.register_model(&mut gpu, parts(2)).await.unwrap();
        let graph = scene.graph.as_ref().unwrap();
        assert_ne!(graph.depth, old_depth);
        assert_eq!(sampled_images(graph), [[1; 2], [1; 2], [2; 2]]);

        let second = scene.register_model(&mut gpu, parts(2)).await.unwrap();
        assert_eq!((first.len(), second.len()), (2, 2));
        for (old, new) in first.iter().zip(&second) {
            assert_ne!(old.0.slot(), new.0.slot());
            assert_ne!(old.1.slot(), new.1.slot());
        }
        let entities: Vec<_> = first
            .into_iter()
            .zip([-1.5, 1.5])
            .map(|(pair, x)| add_instance(&mut world, pair, x))
            .collect();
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
        let expected = capture(&mut reference, &mut gpu, &target, &reference_world).await;
        assert_eq!(
            capture(&mut scene, &mut gpu, &target, &world).await,
            expected
        );
        for (entity, (mesh, material)) in entities.into_iter().zip(second) {
            world.insert(entity, mesh).unwrap();
            world.insert(entity, material).unwrap();
        }
        assert_eq!(
            capture(&mut scene, &mut gpu, &target, &world).await,
            expected
        );
        drop((scene, reference));
        gpu.wait_idle().unwrap();
        assert_eq!(counts(&gpu), device_baseline);
    });
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_before_first_frame_declares_one_shared_image() {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await.unwrap();
        let target = gpu.create_readback_target(SIZE).await.unwrap();
        let baseline = counts(&gpu);
        let mut scene = shadowed_scene(&mut gpu, SceneResources::default()).await;
        let references = scene.register_model(&mut gpu, parts(3)).await.unwrap();
        assert!(scene.graph.is_none());
        let mut world = World::new();
        for (pair, x) in references.into_iter().zip([-1.5, 0.0, 1.5]) {
            add_instance(&mut world, pair, x);
        }
        let placed = capture(&mut scene, &mut gpu, &target, &world).await;
        assert_eq!(
            sampled_images(scene.graph.as_ref().unwrap()),
            [[1; 2], [2; 2]]
        );
        assert_ne!(
            placed,
            capture(&mut scene, &mut gpu, &target, &World::new()).await
        );
        drop(scene);
        gpu.wait_idle().unwrap();
        assert_eq!(counts(&gpu), baseline);
    });
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn model_upload_rejects_a_scene_owned_by_another_device() {
    crate::golden::block_on(async {
        let mut owner = Gpu::open_headless().await.unwrap();
        let mut other = Gpu::open_headless().await.unwrap();
        let mut scene = shadowed_scene(&mut owner, SceneResources::default()).await;
        let before = (counts(&owner), counts(&other));
        assert!(matches!(
            scene.register_model(&mut other, parts(2)).await,
            Err((
                ModelUploadStage::Model,
                GpuError::InvalidHandle("resource scope")
            ))
        ));
        owner.wait_idle().unwrap();
        other.wait_idle().unwrap();
        assert_eq!((counts(&owner), counts(&other)), before);
        assert!(scene.resources.meshes().next().is_none());
        assert!(scene.resources.materials().next().is_none());
    });
}
