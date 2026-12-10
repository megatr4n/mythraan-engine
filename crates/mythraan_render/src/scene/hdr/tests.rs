use super::super::hdr::{HdrTarget, check_display};
use super::*;
use mythraan_gpu::PixelRect;

fn reference(x: f32) -> f32 {
    let x = x.max(0.0);
    ((2.51 * x * x + 0.03 * x) / (2.43 * x * x + 0.59 * x + 0.14)).clamp(0.0, 1.0)
}

fn srgb(x: f32) -> u8 {
    let encoded = if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

#[test]
fn hdr_reference_preserves_highlight_steps_at_fixed_exposure() {
    assert!(check_display(ColorFormat::Rgba8).is_err());
    assert!(check_display(ColorFormat::Bgra8Srgb).is_ok());
    let values = [-65504.0, -1.0, 0.0, 0.18, 1.0, 1.5, 3.0, 65504.0];
    let mapped = values.map(reference);
    assert_eq!(&mapped[..3], &[0.0; 3]);
    assert!(mapped.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(mapped.iter().all(|value| (0.0..=1.0).contains(value)));
    assert!(srgb(mapped[5]) < srgb(mapped[6]));
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn hdr_scene_maps_real_highlights_and_preserves_pixels_outside_the_viewport() -> Result<(), GpuError>
{
    use crate::scene::{SceneRenderer, SceneResources};
    use mythraan_gpu::{
        BufferUpload, IndexedScene, SceneOverlay, ScenePasses, UiFrame, UiMesh, UiTextureUpdate,
        UiVertex,
    };

    let outcome = crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let scene =
            SceneRenderer::new_hdr(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                .await?;
        let color = HdrTarget::new(&mut gpu, [16, 12], ColorFormat::Rgba8Srgb).await?;
        assert!(color.matches(ColorFormat::Rgba8Srgb));
        assert!(!color.matches(ColorFormat::Bgra8Srgb));
        let depth = gpu.create_depth_texture([16, 12], mythraan_gpu::DepthFormat::Depth32Float)?;
        let target = gpu.create_readback_target([32, 24]).await?;
        let viewport = PixelRect {
            origin: [5, 4],
            size: [16, 12],
        };
        let mut painter = gpu
            .create_display_ui_painter(
                ColorFormat::Rgba8Srgb,
                include_str!("../../../shaders/editor_ui.wgsl"),
            )
            .await?;
        painter.prepare(
            &gpu,
            &UiFrame {
                textures: vec![UiTextureUpdate {
                    texture: 1,
                    origin: None,
                    size: [1; 2],
                    pixels: vec![[255; 4]],
                }],
                meshes: vec![UiMesh {
                    texture: 1,
                    clip: PixelRect {
                        origin: [0; 2],
                        size: [32, 24],
                    },
                    vertices: [[24.0, 4.0], [30.0, 4.0], [24.0, 10.0]]
                        .map(|position| UiVertex {
                            position,
                            uv: [0.5; 2],
                            color: [128, 64, 192, 255],
                        })
                        .into(),
                    indices: vec![0, 1, 2],
                }],
                ..UiFrame::default()
            },
            [32, 24],
        )?;
        let frame = &[0; crate::scene::gpu_data::GLOBAL_BYTES];
        let object_buffer = gpu
            .create_buffer(112, mythraan_gpu::BufferKind::Storage)
            .await?;
        let objects = crate::scene::gpu_data::make_group(
            &mut gpu,
            &scene.gpu_data.object_layout,
            &object_buffer,
        )
        .await?;
        gpu.grow_frame_uploads(frame.len() as u64).await?;
        for level in [1.5, 3.0] {
            let rgb = [level, 0.18, 0.5];
            let pixels = gpu
                .capture_hdr_scene(
                    &target,
                    ScenePasses {
                        shadow: None,
                        main: IndexedScene {
                            pipeline: &scene.gpu_data.pipeline,
                            frame: &scene.gpu_data.frame,
                            objects: &objects,
                            depth: &depth,
                            clear: [f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]), 1.0],
                            frame_upload: BufferUpload {
                                buffer: &scene.gpu_data.globals,
                                offset: 0,
                                bytes: frame,
                            },
                            instance_upload: None,
                            instance_count: 0,
                            batches: &[],
                        },
                    },
                    None,
                    (
                        color.composite(viewport),
                        Some(SceneOverlay {
                            viewport,
                            painter: &painter,
                        }),
                    ),
                    || {},
                )
                .await?;
            let sample = |x: usize, y: usize| &pixels[(x + y * 32) * 4..(x + y * 32) * 4 + 4];
            for point in [(5, 4), (20, 15)] {
                assert!(
                    sample(point.0, point.1)
                        .iter()
                        .zip(rgb.map(|x| srgb(reference(x))))
                        .all(|(&actual, expected)| actual.abs_diff(expected) <= 2)
                );
            }
            for point in [(4, 4), (21, 15), (5, 16)] {
                assert_eq!(&sample(point.0, point.1)[..3], &[0, 0, 0]);
            }
            assert!(
                sample(25, 5)
                    .iter()
                    .zip([128_u8, 64, 192, 255])
                    .all(|(&actual, expected)| actual.abs_diff(expected) <= 2)
            );
        }
        Ok(())
    });
    if let Err(error) = &outcome {
        eprintln!("{error}");
    }
    outcome
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn hdr_targets_reuse_and_retire_the_previous_extent() -> Result<(), GpuError> {
    crate::golden::block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let mut scene =
            SceneRenderer::new_hdr(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                .await?;
        let world = World::new();
        let camera = Camera::looking_at(Vec3::new(0.0, 1.0, 4.0), Vec3::ZERO, 1.0).unwrap();
        let small = gpu.create_readback_target([16, 12]).await?;
        let large = gpu.create_readback_target([32, 24]).await?;
        let mut previous: Option<(TextureHandle, mythraan_gpu::DepthTextureHandle)> = None;
        let mut stable_count = None;
        let mut first_pixels = None;
        for (index, (extent, output)) in [
            ([16, 12], &small),
            ([16, 12], &small),
            ([32, 24], &large),
            ([16, 12], &small),
        ]
        .into_iter()
        .enumerate()
        {
            let pixels = scene
                .capture(
                    &mut gpu,
                    output,
                    &world,
                    extent,
                    camera,
                    SceneOptions::default(),
                )
                .await?
                .0;
            gpu.wait_idle()?;
            let graph = scene.graph.as_ref().unwrap();
            let viewport = PixelRect {
                origin: [0; 2],
                size: extent,
            };
            let color = graph
                .hdr
                .as_ref()
                .unwrap()
                .composite(viewport)
                .color
                .clone();
            let handles = (color, graph.depth.clone());
            if let Some(old) = previous.as_ref() {
                assert_eq!(&handles == old, index == 1);
                if index > 1 {
                    assert!(matches!(
                        gpu.destroy_texture(&old.0),
                        Err(GpuError::InvalidHandle(_))
                    ));
                }
            }
            previous = Some(handles);
            let live = gpu.live_resource_count()?;
            assert_eq!(*stable_count.get_or_insert(live), live);
            if extent == [16, 12] {
                assert_eq!(first_pixels.get_or_insert_with(|| pixels.clone()), &pixels);
            }
        }
        Ok(())
    })
}
