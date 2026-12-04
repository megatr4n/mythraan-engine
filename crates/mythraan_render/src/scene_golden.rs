use mythraan_ecs::World;
use mythraan_math::{aabb::Aabb, camera::Camera, glam::Vec3, transform::Transform};

use super::*;
use crate::scene::{
    Material, Mesh, SceneOptions, SceneRenderer, SceneResources, ShadowFilter, ShadowMap,
};

async fn render_scene(shadows: bool) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    render_scene_with(
        if shadows {
            ShadowMap::Map2048
        } else {
            ShadowMap::Off
        },
        None,
        None,
    )
    .await
}

async fn render_scene_with(
    map: ShadowMap,
    rejected_caster: Option<f32>,
    filter_and_offset: Option<(ShadowFilter, f32)>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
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

    if let Some(distance) = rejected_caster {
        use mythraan_math::{
            glam::{Mat4, Quat},
            transform::GlobalTransform,
        };

        let material = world
            .query::<&crate::scene::MaterialRef>()
            .next()
            .unwrap()
            .1
            .clone();
        let entity = world.spawn()?;
        world.insert(entity, cube)?;
        world.insert(entity, material)?;
        world.insert(
            entity,
            GlobalTransform(Mat4::from_scale_rotation_translation(
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::new(-3.0, 5.0, 4.0) * (distance / 5.0),
            )),
        )?;
    }
    if map != ShadowMap::Off {
        renderer.configure_shadows(&mut gpu, map, 12.0).await?;
        if let Some((filter, offset)) = filter_and_offset {
            renderer.set_shadow_filter(filter, offset)?;
        }
    }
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
    assert_eq!(
        (stats.objects, stats.visible),
        (5 + usize::from(rejected_caster.is_some()), 4)
    );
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
    assert_eq!(
        (stats.objects, stats.visible),
        (5 + usize::from(rejected_caster.is_some()), 5)
    );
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
    if rejected_caster.is_some() {
        assert_eq!(stats.casters, 4);
        return Ok(culled);
    }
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
    let _ = block_on(render_scene(false))?;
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
    let image = block_on(render_scene(false))?;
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
    let pixels = block_on(render_scene(false))?;
    compare_pixels(expected, &pixels, "instanced-grid-r5")?;
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn rotated_nonuniform_scene_normal_matches_analytic_pixel() -> Result<(), Box<dyn std::error::Error>>
{
    use mythraan_math::{
        color::Color,
        glam::{Quat, Vec4},
    };

    block_on(async {
        let mut catalog = SceneResources::default();
        let vertices: [[f32; 8]; 3] = [
            [-0.6, -0.5, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.6, -0.5, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.6, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        ];
        let mesh = catalog.insert_mesh(Mesh {
            vertices: vertices
                .into_iter()
                .flatten()
                .flat_map(f32::to_le_bytes)
                .collect(),
            indices: [0u16, 1, 2]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
            bounds: Aabb {
                min: Vec3::new(-0.6, -0.5, 0.0),
                max: Vec3::new(0.6, 0.6, 0.0),
            },
        });
        let base = [0.5, 0.5, 0.5, 1.0];
        let material = catalog.insert_material(Material { base });
        let mut world = World::new();
        let entity = world.spawn()?;
        let rotation = Quat::from_rotation_y(-1.0);
        world.insert(entity, mesh)?;
        world.insert(entity, material)?;
        world.insert(
            entity,
            Transform {
                rotation,
                scale: Vec3::new(2.0, 0.5, 1.5),
                ..Transform::IDENTITY
            },
        )?;
        world.propagate_transforms()?;
        let camera = Camera::looking_at(Vec3::Z * 3.0, Vec3::ZERO, 1.0).unwrap();
        let mut gpu = Gpu::open_headless().await?;
        let target = gpu.create_readback_target(SIZE).await?;
        let mut scene = SceneRenderer::new(&mut gpu, catalog, ColorFormat::Rgba8Srgb).await?;
        let (pixels, stats) = scene
            .capture(
                &mut gpu,
                &target,
                &world,
                SIZE,
                camera,
                SceneOptions::default(),
            )
            .await?;
        assert_eq!(stats.visible, 1);
        let [direction, light] = crate::cube_lighting::light_uniforms().map(Vec4::from_array);
        // The input normal is the scale axis +Z, so normalization cancels
        // its inverse scale. This expectation never reads the packed matrix.
        let linear = crate::cube_lighting::lambert(
            Vec4::from_array(base).truncate(),
            rotation * Vec3::Z,
            direction.truncate(),
            light.truncate(),
            direction.w,
            light.w,
        );
        let expected = Color::from_linear_rgba(linear.extend(1.0).to_array())
            .to_srgba()
            .map(|channel| (channel * 255.0).round() as u8);
        let [width, height] = SIZE.map(|side| side as usize);
        let center = (height / 2 * width + width / 2) * 4;
        let actual = &pixels[center..center + 4];
        assert!(
            actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2),
            "center {actual:?}, expected {expected:?}"
        );
        Ok(())
    })
}

#[test]
#[ignore = "requires native Metal and the owner's external preview directory"]
fn generate_directional_shadow_reference() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::var("MYTHRAAN_R6_PREVIEW")?;
    let dir = Path::new(&dir);
    outside_checkout(dir)?;
    let image = block_on(render_scene(true))?;
    let control = block_on(render_scene(false))?;
    let old = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/r5/scene.pam"))?;
    compare_pixels(
        old.strip_prefix(HEADER)
            .ok_or_else(|| io::Error::other("invalid R5 header"))?,
        &control,
        "r6-unshadowed",
    )?;
    let darkened = image
        .chunks_exact(4)
        .zip(control.chunks_exact(4))
        .filter(|(a, b)| b[0].saturating_sub(a[0]) > 15)
        .count();
    assert!(
        darkened > 12,
        "missing cast shadow ({darkened} darker pixels)"
    );
    fs::write(dir.join("scene.pam"), pam(&image))?;
    Ok(())
}

#[test]
#[ignore = "requires native Metal"]
fn grazing_pcf_keeps_a_flat_receiver_lit() -> Result<(), Box<dyn std::error::Error>> {
    use mythraan_math::glam::Quat;
    block_on(async {
        let mut resources = SceneResources::default();
        let plane = resources.insert_mesh(ground());
        let material = resources.insert_material(Material {
            base: [0.8, 0.8, 0.8, 1.0],
        });
        let mut world = World::new();
        let entity = world.spawn()?;
        world.insert(entity, plane)?;
        world.insert(entity, material)?;
        let light = Vec3::new(-3., 5., 4.).normalize();
        let right = Vec3::Y.cross(light).normalize();
        let up = light.cross(right);
        let normal = (right + up + 0.27 * light).normalize();
        world.insert(
            entity,
            Transform {
                rotation: Quat::from_rotation_arc(Vec3::Y, normal),
                scale: Vec3::splat(6.),
                ..Default::default()
            },
        )?;
        world.propagate_transforms()?;
        let camera = Camera::looking_at(normal * 5., Vec3::ZERO, 1.).unwrap();
        let mut gpu = Gpu::open_headless().await?;
        let target = gpu.create_readback_target(SIZE).await?;
        let mut renderer = SceneRenderer::new(&mut gpu, resources, ColorFormat::Rgba8Srgb).await?;
        let (reference, _) = renderer
            .capture(
                &mut gpu,
                &target,
                &world,
                SIZE,
                camera,
                SceneOptions::default(),
            )
            .await?;
        renderer.enable_shadows(&mut gpu, 10.).await?;
        let (filtered, _) = renderer
            .capture(
                &mut gpu,
                &target,
                &world,
                SIZE,
                camera,
                SceneOptions::default(),
            )
            .await?;
        let mismatches = |pixels: &[u8]| {
            (32..64)
                .flat_map(|y| (32..64).map(move |x| (y * 96 + x) * 4))
                .filter(|&i| reference[i].abs_diff(pixels[i]) > 1)
                .count()
        };
        assert_eq!(
            mismatches(&filtered),
            0,
            "PCF self-shadowed the interior of the plane"
        );
        renderer.set_shadow_filter(crate::scene::ShadowFilter::Pcf, 0.)?;
        let (unbiased, _) = renderer
            .capture(
                &mut gpu,
                &target,
                &world,
                SIZE,
                camera,
                SceneOptions::default(),
            )
            .await?;
        assert!(
            mismatches(&unbiased) > 20,
            "fixture missed the zero-offset mutation"
        );
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn directional_shadow_scene_matches_golden() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/r6");
    let metadata = fs::read_to_string(root.join("scene.meta"))?;
    let (metadata, shadow_settings) = metadata
        .split_once("camera_eye_m=")
        .ok_or_else(|| io::Error::other("missing R6 shadow metadata"))?;
    validate_metadata(metadata, "directional-shadow-r6")?;
    assert_eq!(
        shadow_settings,
        concat!(
            "3,4.3,5.5\n",
            "camera_target_m=0,0.5,0\n",
            "surface_to_light_direction=-3,5,4\n",
            "shadow_resolution=2048\n",
            "shadow_format=Depth32Float\n",
            "shadow_filter=pcf-3x3-nearest\n",
            "shadow_constant_bias=1\n",
            "shadow_slope_bias=1.5\n",
            "shadow_normal_bias_texels=1.5\n",
            "shadow_radius_m=11.463093\n",
            "shadow_half_width_m=16\n",
            "shadow_texel_m=0.015625\n",
            "shadow_distance_m=12\n",
            "shadow_casters=4\n",
        )
    );
    let reference = fs::read(root.join("scene.pam"))?;
    let expected = reference
        .strip_prefix(HEADER)
        .ok_or_else(|| io::Error::other("invalid R6 PAM header"))?;
    // Keep checking the approved reference at the offset recorded in its metadata.
    let with_shadows = block_on(render_scene_with(
        ShadowMap::Map2048,
        None,
        Some((ShadowFilter::Pcf, 1.5)),
    ))?;
    compare_pixels(expected, &with_shadows, "directional-shadow-r6")?;

    let no_shadows = block_on(render_scene(false))?;
    let r5 = fs::read(root.join("../r5/scene.pam"))?;
    let control = pam(&no_shadows);
    let first_difference = r5.iter().zip(&control).position(|(a, b)| a != b);
    assert_eq!(control.len(), r5.len(), "R5 control PAM length");
    assert_eq!(
        first_difference, None,
        "R5 unshadowed PAM must match exactly"
    );
    let rgb = |pixels: &[u8], x: usize, y: usize| {
        let start = (y * SIZE[0] as usize + x) * 4;
        [pixels[start], pixels[start + 1], pixels[start + 2]]
    };
    // The lower-right edge of the green cube meets the shadow on the ground.
    // Test the first ground pixel at the contact, an interior shadow pixel,
    // and a well-lit patch on the far side of the ground.
    for (x, y) in [(67, 59), (72, 56)] {
        let shadowed = rgb(&with_shadows, x, y);
        let lit = rgb(&no_shadows, x, y);
        let ambient = [69, 68, 67];
        assert!(
            shadowed
                .iter()
                .zip(ambient)
                .all(|(a, b)| a.abs_diff(b) <= 2)
                && lit[0].saturating_sub(shadowed[0]) > 50,
            "ground at ({x}, {y}) should retain ambient light in the cast shadow"
        );
    }
    let (x, y) = (24, 56);
    assert_eq!(rgb(&with_shadows, x, y), rgb(&no_shadows, x, y));
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn rejected_caster_does_not_change_scene_pixels() -> Result<(), Box<dyn std::error::Error>> {
    block_on(async {
        let reference = render_scene(true).await?;
        for distance in [65_536.0, 4_194_304.0, 1e9] {
            let image = render_scene_with(ShadowMap::Map2048, Some(distance), None).await?;
            assert!(
                reference == image,
                "a rejected caster changed pixels at {distance} m"
            );
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn default_shadow_filter_softens_hard_shadow_edge() -> Result<(), Box<dyn std::error::Error>> {
    block_on(async {
        let default = render_scene(true).await?;
        let hard =
            render_scene_with(ShadowMap::Map2048, None, Some((ShadowFilter::Hard, 2.5))).await?;
        let red = |pixels: &[u8], x: usize, y: usize| pixels[(y * SIZE[0] as usize + x) * 4];
        assert_eq!(red(&default, 72, 56), red(&hard, 72, 56));
        let edge = red(&default, 59, 42);
        assert!(
            edge > red(&hard, 59, 42) + 10 && edge < 134,
            "default edge red was {edge}"
        );
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn smaller_shadow_map_preserves_scene_contact_and_lit_ground()
-> Result<(), Box<dyn std::error::Error>> {
    block_on(async {
        let reference = render_scene(true).await?;
        let small = render_scene_with(ShadowMap::Map1024, None, None).await?;
        let difference = compare::measure(&reference, &small)
            .ok_or_else(|| io::Error::other("invalid shadow readback"))?;
        eprintln!("1024 vs 2048: {difference:?}");
        for (x, y) in [(67, 59), (72, 56), (24, 56)] {
            let i = (SIZE[0] as usize * y + x) * 4;
            assert_eq!(
                &small[i..i + 4],
                &reference[i..i + 4],
                "(x, y) = ({x}, {y})"
            );
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn r6_pcf_keeps_unoccluded_cube_faces_lit() -> Result<(), Box<dyn std::error::Error>> {
    let off = block_on(render_scene(false))?;
    let hard = block_on(render_scene_with(
        ShadowMap::Map2048,
        None,
        Some((ShadowFilter::Hard, 2.5)),
    ))?;
    let pcf = block_on(render_scene(true))?;
    let rgb = |frame: &[u8], (x, y): (usize, usize)| -> [u8; 3] {
        let offset = (y * SIZE[0] as usize + x) * 4;
        [frame[offset], frame[offset + 1], frame[offset + 2]]
    };
    // Interior pixels on the three +Z faces. The CPU camera and light-ray
    // oracle confirms these points and their PCF neighborhoods are clear
    // of the other cubes. The unshadowed colors also identify the +Z faces.
    let mut failed = Vec::new();
    for (xy, expected) in [
        ((33, 45), [186, 45, 54]),
        ((33, 50), [186, 45, 54]),
        ((49, 43), [186, 45, 54]),
        ((51, 47), [186, 45, 54]),
        ((56, 53), [46, 168, 63]),
        ((54, 54), [46, 168, 63]),
        ((58, 56), [46, 168, 63]),
        ((60, 59), [46, 168, 63]),
    ] {
        assert_eq!(rgb(&off, xy), expected, "unshadowed +Z pixel at {xy:?}");
        assert_eq!(rgb(&hard, xy), expected, "hard-shadow pixel at {xy:?}");
        let actual = rgb(&pcf, xy);
        if actual.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 2) {
            failed.push((xy, expected, actual));
        }
    }
    assert!(
        failed.is_empty(),
        "PCF self-shadowed interior pixels: {failed:?}"
    );
    // This is the first ground pixel at the green cube's contact.
    let contact = (67, 59);
    assert_eq!(rgb(&pcf, contact), [69, 68, 67]);
    assert!(rgb(&off, contact)[0].saturating_sub(rgb(&pcf, contact)[0]) > 50);
    Ok(())
}
