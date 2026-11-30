use mythraan_ecs::World;
use mythraan_math::{aabb::Aabb, camera::Camera, glam::Vec3, transform::Transform};

use super::*;
use crate::scene::{Material, Mesh, SceneOptions, SceneRenderer, SceneResources};

async fn render_scene() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut catalog = SceneResources::default();
    let ground_mesh = catalog.insert_mesh(ground());
    let cube_mesh = Mesh::unit_cube();
    let cube_center_y = -cube_mesh.bounds.min.y;
    let cube = catalog.insert_mesh(cube_mesh);
    let grey = catalog.insert_material(Material {
        base: [0.30, 0.29, 0.28, 1.0],
    });
    let red = catalog.insert_material(Material {
        base: [0.72, 0.04, 0.06, 1.0],
    });
    let green = catalog.insert_material(Material {
        base: [0.04, 0.60, 0.08, 1.0],
    });
    let mut world = World::new();
    let floor = world.spawn()?;
    world.insert(floor, ground_mesh)?;
    world.insert(floor, grey)?;
    world.insert(
        floor,
        Transform {
            scale: Vec3::new(6.0, 1.0, 6.0),
            ..Transform::IDENTITY
        },
    )?;
    let camera = Camera::looking_at(Vec3::new(3.0, 4.3, 5.5), Vec3::new(0.0, 0.5, 0.0), 2.0)
        .ok_or_else(|| io::Error::other("invalid scene fixture camera"))?;
    let mut gpu = Gpu::open_headless().await?;
    let target = gpu.create_readback_target(SIZE).await?;
    let mut renderer = SceneRenderer::new(&mut gpu, catalog, ColorFormat::Rgba8Srgb).await?;

    world.propagate_transforms()?;
    let (_, floor_only) = renderer
        .capture(
            &mut gpu,
            &target,
            &world,
            SIZE,
            camera,
            SceneOptions::default(),
        )
        .await?;
    assert_eq!(floor_only.visible, 1);
    for (x, z, material) in [
        (-1.3, 0.1, red.clone()),
        (-0.1, -1.1, red.clone()),
        (1.35, 0.25, green),
        (100.0, 0.0, red),
    ] {
        let entity = world.spawn()?;
        world.insert(entity, cube.clone())?;
        world.insert(entity, material)?;
        world.insert(
            entity,
            Transform {
                translation: Vec3::new(x, cube_center_y, z),
                ..Transform::IDENTITY
            },
        )?;
    }
    world.propagate_transforms()?;

    let (culled, stats) = renderer
        .capture(
            &mut gpu,
            &target,
            &world,
            SIZE,
            camera,
            SceneOptions::default(),
        )
        .await?;
    assert_eq!((stats.objects, stats.visible, stats.invalid), (5, 4, 0));
    let (full, stats) = renderer
        .capture(
            &mut gpu,
            &target,
            &world,
            SIZE,
            camera,
            SceneOptions {
                cull: false,
                ..Default::default()
            },
        )
        .await?;
    assert_eq!((stats.objects, stats.visible), (5, 5));
    assert_eq!(
        culled, full,
        "offscreen instance affected the rendered scene"
    );
    let pixels = culled.as_chunks::<4>().0;
    let red_count = pixels
        .iter()
        .filter(|[r, g, b, _]| {
            u16::from(*r) * 2 > u16::from(*g) * 3 && u16::from(*r) * 2 > u16::from(*b) * 3
        })
        .count();
    let green_count = pixels
        .iter()
        .filter(|[r, g, b, _]| {
            u16::from(*g) * 2 > u16::from(*r) * 3 && u16::from(*g) * 2 > u16::from(*b) * 3
        })
        .count();
    assert!(
        red_count > 25 && green_count > 25,
        "expected both cube materials in batches with nonzero first_instance: red={red_count}, green={green_count}"
    );
    let partial = SceneOptions {
        partial_uploads: true,
        ..Default::default()
    };
    let (primed, _) = renderer
        .capture(&mut gpu, &target, &world, SIZE, camera, partial)
        .await?;
    assert_eq!(primed, culled);
    let (unchanged, _) = renderer
        .capture(&mut gpu, &target, &world, SIZE, camera, partial)
        .await?;
    assert_eq!(unchanged, culled);
    let (mover, _) = world
        .query::<&Transform>()
        .find(|(_, transform)| transform.translation.x == -1.3)
        .ok_or_else(|| io::Error::other("fixture mover is missing"))?;
    world
        .get_mut::<Transform>(mover)
        .ok_or_else(|| io::Error::other("fixture transform is missing"))?
        .translation
        .x += 0.3;
    world.propagate_transforms()?;
    let (partial_image, _) = renderer
        .capture(&mut gpu, &target, &world, SIZE, camera, partial)
        .await?;
    let (full_image, _) = renderer
        .capture(
            &mut gpu,
            &target,
            &world,
            SIZE,
            camera,
            SceneOptions::default(),
        )
        .await?;
    assert_ne!(partial_image, culled);
    assert_eq!(
        partial_image, full_image,
        "partial upload differs from the full-upload control"
    );
    Ok(culled)
}

fn ground() -> Mesh {
    let vertices: [[f32; 8]; 4] = [
        [-0.5, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 0.0],
        [0.5, 0.0, 0.5, 0.0, 1.0, 0.0, 1.0, 0.0],
        [0.5, 0.0, -0.5, 0.0, 1.0, 0.0, 1.0, 1.0],
        [-0.5, 0.0, -0.5, 0.0, 1.0, 0.0, 0.0, 1.0],
    ];
    Mesh {
        vertices: vertices
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect(),
        indices: [0u16, 1, 2, 0, 2, 3]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
        bounds: Aabb {
            min: Vec3::new(-0.5, 0.0, -0.5),
            max: Vec3::new(0.5, 0.0, 0.5),
        },
    }
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn instanced_scene_preserves_pixels_when_culling_offscreen_objects()
-> Result<(), Box<dyn std::error::Error>> {
    let _ = block_on(render_scene())?;
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter and an external reference output directory"]
fn generate_instanced_scene_reference() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::var("MYTHRAAN_R5_PREVIEW")?;
    let dir = Path::new(&dir);
    outside_checkout(dir)?;
    let stamp = std::env::var("MYTHRAAN_R5_REVISION")?;
    if !valid_revision(&stamp) {
        return Err(io::Error::other("expected a full reference revision").into());
    }
    let image = block_on(render_scene())?;
    fs::write(dir.join("scene.pam"), pam(&image))?;
    fs::write(
        dir.join("scene.meta"),
        format!(
            "{}renderer_revision={stamp}\n",
            metadata_prefix("instanced-grid-r5")
        ),
    )?;
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn instanced_scene_matches_golden() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/r5");
    validate_metadata(
        &fs::read_to_string(root.join("scene.meta"))?,
        "instanced-grid-r5",
    )?;
    let reference = fs::read(root.join("scene.pam"))?;
    let expected = reference
        .strip_prefix(HEADER)
        .ok_or_else(|| io::Error::other("unexpected R5 PAM header"))?;
    let pixels = block_on(render_scene())?;
    compare_pixels(expected, &pixels, "instanced-grid-r5")?;
    Ok(())
}
