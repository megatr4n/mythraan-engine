use mythraan_gpu::{Gpu, TextureKind};

use super::*;
use crate::golden::block_on;

#[test]
#[ignore = "requires a native Metal adapter"]
fn indexed_passes_encode_in_order_and_allow_a_separate_color_target() -> Result<(), GpuError> {
    block_on(async {
        let size = [32, 32];
        let mut gpu = Gpu::open_headless().await?;
        let target = gpu.create_readback_target(size).await?;
        let intermediate = gpu
            .create_texture(size, ColorFormat::Rgba8Srgb, TextureKind::ColorTarget)
            .await?;
        let mut cube = Cube::new(&mut gpu, ColorFormat::Rgba8Srgb, false, CubeMode::Debug).await?;
        cube.graph = cube.prepare_graph(&mut gpu, size, TextureUse::COPY_SRC)?;
        let graph = cube.graph.as_ref().unwrap();
        let uniform = cube.frame_uniform(size)?;
        let vertices = [&cube.vertices];
        let (groups, count) = cube.bind_groups();
        let pass = |color, clear, uploads_uniform: bool| {
            let mut pass =
                cube.graph_pass(graph, &vertices, &groups[..count], uniform.as_bytes())?;
            pass.color = color;
            pass.clear = clear;
            if !uploads_uniform {
                pass.draw.uniform = None;
            }
            Ok::<_, GpuError>(pass)
        };
        let red = [1.0, 0.0, 0.0, 1.0];
        let green = [0.0, 1.0, 0.0, 1.0];
        // Exercise two targets and order at the GPU boundary. The graph compiler
        // prevents two writers of its own exported resource.
        let commands = [
            pass(Some(&intermediate), red, false)?,
            pass(None, red, false)?,
            pass(None, green, true)?,
        ];
        let image = gpu.capture_indexed_passes_rgba8(&target, &commands).await?;
        assert_eq!(&image[..4], &[0, 255, 0, 255]);
        gpu.destroy_texture(&intermediate)?;
        assert!(matches!(
            gpu.capture_indexed_passes_rgba8(&target, &commands).await,
            Err(GpuError::InvalidHandle("texture"))
        ));
        Ok(())
    })
}
