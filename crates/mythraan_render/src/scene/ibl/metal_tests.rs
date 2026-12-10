use super::*;
use crate::scene::{
    Material, ModelPart, PbrModelPart, SceneOptions, SceneResources,
    ibl::bake::{Bake, CUBE_EDGE, CUBE_MIPS, LUT_EDGE},
};
use mythraan_assets::MetallicRoughness;
use mythraan_ecs::World;
use mythraan_gpu::{ColorFormat, TextureHandle};
use mythraan_math::{camera::Camera, glam::Vec3, transform::Transform};

const FACES: [[u8; 4]; 6] = [
    [200, 32, 40, 255],
    [58, 155, 57, 255],
    [22, 55, 195, 255],
    [80, 64, 100, 255],
    [161, 85, 31, 255],
    [35, 135, 102, 255],
];
const ROUGH: [u8; 4] = [35, 65, 118, 255];

fn bake_fixture(rough: Option<[u8; 4]>) -> Bake {
    let mut cube = Vec::new();
    for mip in 0..CUBE_MIPS {
        let texels = (CUBE_EDGE >> mip).pow(2);
        for face in FACES {
            let color = if mip == CUBE_MIPS - 1 {
                rough.unwrap_or(face)
            } else {
                face
            };
            for _ in 0..texels {
                cube.extend(color);
            }
        }
    }
    let mut sh = [Vec3::ZERO; 9];
    sh[0] = Vec3::splat(0.2 / 0.282095);
    Bake {
        cube,
        lut: [255, 0, 0, 255].repeat(LUT_EDGE * LUT_EDGE),
        sh,
    }
}

fn srgb(value: f32) -> u8 {
    let transfer = if value <= 0.0031308 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (255.0 * transfer).round() as u8
}

fn assert_pixel(rgb: [u8; 3], linear: [f32; 3], tolerance: u8) {
    let expected = linear.map(srgb);
    assert!(
        rgb.into_iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= tolerance),
        "GPU {rgb:?}, expected {expected:?}"
    );
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn ibl_cube_samples_six_axes_and_filters_the_face_boundary() -> Result<(), GpuError> {
    use mythraan_gpu::{BufferKind, BufferUpload, DepthFormat, IndexedDraw, RenderPipelineDesc};

    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let environment = EnvironmentGpu::upload(&mut gpu, &bake_fixture(None)).await?;
        let layout = gpu
            .create_bind_group_layout(&EnvironmentGpu::layouts())
            .await?;
        let group = gpu
            .create_bind_group(&layout, &environment.entries())
            .await?;
        let shader = gpu
            .create_shader(
                r"
            @group(0) @binding(5) var cube: texture_cube<f32>;
            @group(0) @binding(7) var linear: sampler;
            @vertex fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                let triangle = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
                return vec4f(triangle[index], 0.5, 1.0);
            }
            @fragment fn sample_face(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
                let directions = array(
                    vec3f(1.0,0.0,0.0), vec3f(-1.0,0.0,0.0), vec3f(0.0,1.0,0.0),
                    vec3f(0.0,-1.0,0.0), vec3f(0.0,0.0,1.0), vec3f(0.0,0.0,-1.0),
                    vec3f(1.0,0.0,1.0)
                );
                return textureSampleLevel(cube, linear, directions[u32(pixel.x)], 0.0);
            }
        ",
            )
            .await?;
        let depth_format = DepthFormat::Depth32Float;
        let pipeline = gpu
            .create_render_pipeline_with_depth(
                RenderPipelineDesc {
                    shader,
                    groups: vec![layout],
                    vertex_entry: "vertex".into(),
                    fragment_entry: "sample_face".into(),
                    vertex_buffers: vec![],
                    target: ColorFormat::Rgba8Srgb,
                },
                depth_format,
            )
            .await?;
        let target = gpu.create_readback_target([7, 1]).await?;
        let depth = gpu.create_depth_texture([7, 1], depth_format)?;
        let indices = gpu.create_buffer(8, BufferKind::Index).await?;
        gpu.write_buffers(&[BufferUpload {
            buffer: &indices,
            offset: 0,
            bytes: &[0, 0, 1, 0, 2, 0, 0, 0],
        }])
        .await?;
        let rgb = gpu
            .capture_indexed_rgba8(
                &target,
                [0.0; 4],
                IndexedDraw {
                    pipeline: &pipeline,
                    vertex_buffers: &[],
                    groups: &[&group],
                    index_buffer: &indices,
                    indices: 0..3,
                    depth: &depth,
                    uniform: None,
                },
            )
            .await?;
        for (pixel, face) in rgb.chunks_exact(4).zip(FACES) {
            assert_pixel(
                pixel[..3].try_into().unwrap(),
                [face[0], face[1], face[2]].map(|x| f32::from(x) / 255.0),
                2,
            );
        }
        let boundary =
            std::array::from_fn(|i| (f32::from(FACES[0][i]) + f32::from(FACES[4][i])) / 510.0);
        assert_pixel(rgb[24..27].try_into().unwrap(), boundary, 3);
        Ok(())
    })
}

async fn center(
    scene: &mut SceneRenderer,
    gpu: &mut Gpu,
    target: &TextureHandle,
    world: &World,
    extent: [u32; 2],
    eye: Vec3,
) -> Result<[u8; 3], GpuError> {
    let camera = Camera::looking_at(eye, Vec3::ZERO, 1.0).unwrap();
    let (pixels, stats) = scene
        .capture(gpu, target, world, extent, camera, SceneOptions::default())
        .await?;
    assert!(stats.visible > 0);
    let i = ((extent[1] / 2 * extent[0] + extent[0] / 2) * 4) as usize;
    Ok(pixels[i..i + 3].try_into().unwrap())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn ibl_pbr_matches_diffuse_and_roughness_controls_and_reuses_resources() -> Result<(), GpuError> {
    use crate::scene::material_tests::quad;

    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let start_count = gpu.live_resource_count()?;
        let environment =
            Arc::new(EnvironmentGpu::upload(&mut gpu, &bake_fixture(Some(ROUGH))).await?);
        let environment_count = gpu.live_resource_count()?;
        let mut scene =
            SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb).await?;
        scene
            .enable_ibl_shadows(&mut gpu, Arc::clone(&environment), 8.0)
            .await?;
        scene.set_editor_daylight(Vec3::new(0.0, 1.0, -1.0))?;
        let make = |metallic, roughness| PbrModelPart {
            base: ModelPart {
                mesh: quad(),
                material: Material { base: [1.0; 4] },
                base_color_texture: None,
            },
            surface: MetallicRoughness {
                metallic,
                roughness,
                texture: None,
            },
        };
        let parts = scene
            .register_pbr_model(
                &mut gpu,
                vec![make(1.0, 0.09), make(1.0, 1.0), make(0.0, 0.09)],
            )
            .await
            .expect("upload three fixture materials");
        let (mesh, metal) = &parts[0];
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, mesh.clone()).unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        world.insert(entity, metal.clone()).unwrap();
        world.propagate_transforms().unwrap();
        let extent = [65; 2];
        let target = gpu.create_readback_target(extent).await?;
        let wide = [81; 2];
        let resized = gpu.create_readback_target(wide).await?;
        let eye = 3.0 * Vec3::Z;
        let color = |face: [u8; 4]| std::array::from_fn(|i| f32::from(face[i]) / 255.0);
        let sharp = center(&mut scene, &mut gpu, &target, &world, extent, eye).await?;
        assert_pixel(sharp, color(FACES[4]), 2);
        assert_pixel(
            center(
                &mut scene,
                &mut gpu,
                &target,
                &world,
                extent,
                Vec3::new(3.1, 0.0, 1.0),
            )
            .await?,
            color(FACES[1]),
            2,
        );
        world.insert(entity, parts[1].1.clone()).unwrap();
        assert_pixel(
            center(&mut scene, &mut gpu, &target, &world, extent, eye).await?,
            color(ROUGH),
            2,
        );
        world.insert(entity, parts[2].1.clone()).unwrap();
        let diffuse = color(FACES[4]).map(|value| 0.96 * 0.2 + 0.04 * value);
        assert_pixel(
            center(&mut scene, &mut gpu, &target, &world, extent, eye).await?,
            diffuse,
            2,
        );

        scene.set_editor_daylight(Vec3::new(1.0, 0.25, 1.0))?;
        let lit = center(&mut scene, &mut gpu, &target, &world, extent, eye).await?;
        let blocker = world.spawn().unwrap();
        world.insert(blocker, mesh.clone()).unwrap();
        world.insert(blocker, parts[2].1.clone()).unwrap();
        world
            .insert(
                blocker,
                Transform {
                    translation: Vec3::new(0.55, 0.1375, 0.55),
                    scale: Vec3::splat(0.22),
                    ..Transform::IDENTITY
                },
            )
            .unwrap();
        world.propagate_transforms().unwrap();
        let shaded = center(&mut scene, &mut gpu, &target, &world, extent, eye).await?;
        assert_pixel(shaded, diffuse, 2);
        assert!(
            lit.into_iter()
                .zip(shaded)
                .all(|(lit, shaded)| lit > shaded + 8),
            "directional light {lit:?}, occluded {shaded:?}"
        );
        assert!(world.despawn(blocker));
        world.propagate_transforms().unwrap();
        scene.set_editor_daylight(Vec3::new(0.0, 1.0, -1.0))?;
        gpu.wait_idle()?;
        let steady_count = gpu.live_resource_count()?;
        world.insert(entity, metal.clone()).unwrap();
        assert_eq!(
            center(&mut scene, &mut gpu, &resized, &world, wide, eye).await?,
            sharp
        );
        gpu.wait_idle()?;
        assert_eq!(gpu.live_resource_count()?, steady_count);
        assert!(Arc::ptr_eq(
            scene.gpu_data.environment.as_ref().unwrap(),
            &environment
        ));
        assert!(matches!(
            scene.configure_shadows(&mut gpu, ShadowMap::Off, 8.0).await,
            Err(GpuError::InvalidDescriptor(
                "Studio IBL requires directional shadows"
            ))
        ));
        assert_eq!(
            center(&mut scene, &mut gpu, &resized, &world, wide, eye).await?,
            sharp
        );
        drop(scene);
        gpu.destroy_texture(&resized)?;
        gpu.destroy_texture(&target)?;
        gpu.wait_idle()?;
        assert_eq!(gpu.live_resource_count()?, environment_count);
        drop(environment);
        gpu.wait_idle()?;
        assert_eq!(gpu.live_resource_count()?, start_count);
        Ok(())
    })
}
