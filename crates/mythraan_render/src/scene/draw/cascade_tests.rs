use super::*;
use mythraan_math::glam::Mat4;
use mythraan_math::transform::GlobalTransform;
use std::sync::Arc;

fn sample(pixels: &[u8], [width, height]: [u32; 2], camera: Camera, point: Vec3) -> u8 {
    let clip = (scene_projection([width, height]).unwrap() * camera.view()).project_point3(point);
    let x = ((clip.x * 0.5 + 0.5) * width as f32) as usize;
    let y = ((0.5 - clip.y * 0.5) * height as f32) as usize;
    assert!(x < width as usize && y < height as usize);
    pixels[(y * width as usize + x) * 4]
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn cascades_cast_contact_shadows_across_the_split_and_reuse_maps_on_resize() -> Result<(), GpuError>
{
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let size = [512; 2];
        let target = gpu.create_readback_target(size).await?;
        let resized = [256, 176];
        let other = gpu.create_readback_target(resized).await?;
        let baseline = gpu.live_resource_count()?;
        let mut resources = SceneResources::default();
        let mesh = resources.insert_mesh(Mesh::unit_cube());
        let material = resources.insert_material(crate::scene::Material {
            base: [0.5, 0.5, 0.5, 1.0],
        });
        let mut scene = SceneRenderer::new(&mut gpu, resources, ColorFormat::Rgba8Srgb).await?;
        let environment = Arc::new(crate::scene::EnvironmentGpu::studio(&mut gpu).await?);
        scene
            .enable_ibl_shadows(&mut gpu, environment, 30.0)
            .await?;
        scene.configure_shadow_cascades(&mut gpu).await?;
        scene.set_editor_daylight(Vec3::new(0.65, 1.0, 0.50))?;
        let eye = Vec3::new(0.0, 1.8, 2.0);
        let world = &mut World::new();
        let ground = world.spawn().unwrap();
        world.insert(ground, mesh.clone()).unwrap();
        world.insert(ground, material.clone()).unwrap();
        world
            .insert(
                ground,
                GlobalTransform(Mat4::from_scale_rotation_translation(
                    Vec3::new(48., 0.5, 48.),
                    mythraan_math::glam::Quat::IDENTITY,
                    Vec3::new(0., -0.25, -19.),
                )),
            )
            .unwrap();
        let mut casters = Vec::new();
        for (distance, x, scale) in [
            (5.5, -0.7, Vec3::new(0.26, 0.68, 0.26)),
            (9.6, -1.6, Vec3::new(0.25, 0.98, 1.0)),
            (17., 2.0, Vec3::new(0.32, 1.12, 0.32)),
            (31.5, 5.5, Vec3::new(0.5, 1.8, 0.5)),
        ] {
            let base = Vec3::new(x, 0., eye.z - distance);
            let entity = world.spawn().unwrap();
            world.insert(entity, material.clone()).unwrap();
            world
                .insert(
                    entity,
                    GlobalTransform(Mat4::from_scale_rotation_translation(
                        scale,
                        mythraan_math::glam::Quat::IDENTITY,
                        base + Vec3::Y * (scale.y * 0.5),
                    )),
                )
                .unwrap();
            casters.push((entity, base, scale));
        }
        let face_points = casters
            .iter()
            .take(3)
            .flat_map(|(_, base, scale)| {
                [-0.22, 0., 0.22].map(|offset| *base + *scale * Vec3::new(offset, 1., offset))
            })
            .collect::<Vec<_>>();
        let mut lit_faces = Vec::new();
        for (dx, dz, turn) in [(0., 0., 0.), (0.001, 0., 0.), (0.32, 0.55, 0.02)] {
            let position = eye + Vec3::new(dx, 0., dz);
            let camera =
                Camera::looking_at(position, position - Vec3::Z + Vec3::X * turn, 1.).unwrap();
            let (lit, _) = scene
                .capture(
                    &mut gpu,
                    &target,
                    world,
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            for (entity, _, _) in &casters {
                world.insert(*entity, mesh.clone()).unwrap();
            }
            let (shadowed, stats) = scene
                .capture(
                    &mut gpu,
                    &target,
                    world,
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            assert!(stats.cascade_casters.iter().all(|count| *count >= 3));
            if dx == 0. {
                lit_faces.extend(
                    face_points
                        .iter()
                        .map(|point| sample(&shadowed, size, camera, *point)),
                );
            }
            for (index, (_, base, scale)) in casters.iter().enumerate() {
                let ground_sample = *base - Vec3::new(0.65, 0., 0.50) * (scale.y * 0.65);
                let a = sample(&lit, size, camera, ground_sample);
                let b = sample(&shadowed, size, camera, ground_sample);
                if index == 3 {
                    assert_eq!(a, b, "lit receiver outside 30 m");
                } else {
                    assert!(
                        a > b.saturating_add(10),
                        "shadow {index} at camera shift ({dx}, {dz}), yaw {turn}: {a} vs {b}"
                    );
                }
            }
            for (entity, _, _) in &casters {
                world.remove::<MeshRef>(*entity).unwrap();
            }
        }
        let active = scene.gpu_data.shadow.as_ref().unwrap();
        let maps = [active.map.clone(), active.far.as_ref().unwrap().map.clone()];
        let camera = Camera::looking_at(eye, eye - Vec3::Z, 1.).unwrap();
        scene
            .capture(
                &mut gpu,
                &other,
                world,
                resized,
                camera,
                SceneOptions::default(),
            )
            .await?;
        let active = scene.gpu_data.shadow.as_ref().unwrap();
        assert_eq!(
            [&active.map, &active.far.as_ref().unwrap().map],
            maps.each_ref()
        );
        // Keep the same materials and IBL but put every receiver past the single-map cutoff.
        scene.enable_shadows(&mut gpu, 0.11).await?;
        for (entity, _, _) in &casters {
            world.insert(*entity, mesh.clone()).unwrap();
        }
        let (control, _) = scene
            .capture(
                &mut gpu,
                &target,
                world,
                size,
                camera,
                SceneOptions::default(),
            )
            .await?;
        for (index, (&point, with_cascades)) in face_points.iter().zip(lit_faces).enumerate() {
            let full_light = sample(&control, size, camera, point);
            assert!(
                with_cascades.abs_diff(full_light) <= 2,
                "sunlit face sample {index}: {with_cascades} vs {full_light}"
            );
        }
        gpu.wait_idle()?;
        for retired in &maps {
            assert!(matches!(
                gpu.destroy_depth_texture(retired),
                Err(GpuError::InvalidHandle(_))
            ));
        }
        drop(scene);
        gpu.wait_idle()?;
        assert_eq!(gpu.live_resource_count()?, baseline);
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn enabling_cascades_grows_staging_when_the_instance_table_still_fits() -> Result<(), GpuError> {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let size = [32; 2];
        let target = gpu.create_readback_target(size).await?;
        let mut resources = SceneResources::default();
        let mesh = resources.insert_mesh(Mesh::unit_cube());
        let material = resources.insert_material(crate::scene::Material { base: [0.5; 4] });
        let mut scene = SceneRenderer::new(&mut gpu, resources, ColorFormat::Rgba8Srgb).await?;
        scene.enable_shadows(&mut gpu, 30.0).await?;
        let camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 1.).unwrap();
        let mut world = World::new();
        let entities = std::array::from_fn::<_, 3, _>(|index| {
            let entity = world.spawn().unwrap();
            world.insert(entity, mesh.clone()).unwrap();
            world.insert(entity, material.clone()).unwrap();
            world
                .insert(
                    entity,
                    GlobalTransform(Mat4::from_translation(Vec3::new(index as f32, 0., -5.))),
                )
                .unwrap();
            entity
        });
        let (_, single) = scene
            .capture(
                &mut gpu,
                &target,
                &world,
                size,
                camera,
                SceneOptions::default(),
            )
            .await?;
        assert_eq!(single.visible + single.casters, 6);
        let storage = scene.table.as_ref().unwrap().buffer.clone();
        assert!(world.despawn(entities[2]));
        scene.configure_shadow_cascades(&mut gpu).await?;
        let (_, cascaded) = scene
            .capture(
                &mut gpu,
                &target,
                &world,
                size,
                camera,
                SceneOptions::default(),
            )
            .await?;
        assert_eq!((cascaded.visible, cascaded.cascade_casters), (2, [2, 2]));
        assert_eq!(scene.table.as_ref().unwrap().buffer, storage);
        Ok(())
    })
}
