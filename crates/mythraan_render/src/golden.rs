use std::{fs, io, path::Path, time::SystemTime};

use mythraan_gpu::{ColorFormat, Gpu, GpuError};

use crate::{
    cube::{Cube, CubeMode},
    graph::TextureUse,
};

#[path = "golden_compare.rs"]
mod compare;
#[path = "golden_faces.rs"]
mod faces;

const SIZE: [u32; 2] = [96, 96];
const PIXELS: usize = 96 * 96;
const HEADER: &[u8] = b"P7\nWIDTH 96\nHEIGHT 96\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n";
const METADATA: &str = concat!(
    "width=96\nheight=96\n",
    "encoding=srgb-rgba8\n",
    "sample_count=1\n",
    "tier=0\n",
    "backend=Metal\n",
    "adapter=Intel Iris Plus Graphics 640\n",
);

pub(super) fn block_on<T>(future: impl Future<Output = T>) -> T {
    use std::{
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
    };
    struct ThreadWake(thread::Thread);
    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

async fn render(mode: CubeMode, reverse: bool) -> Result<Vec<u8>, GpuError> {
    let mut gpu = Gpu::open_headless().await?;
    eprintln!("{}", gpu.adapter_report(None)?);
    let target = gpu.create_readback_target(SIZE).await?;
    let mut cube = Cube::new(&mut gpu, ColorFormat::Rgba8Srgb, reverse, mode).await?;
    cube.graph = cube.prepare_graph(&mut gpu, SIZE, TextureUse::COPY_SRC)?;
    cube.capture(&mut gpu, &target, SIZE).await
}

fn pam(pixels: &[u8]) -> Vec<u8> {
    [HEADER, pixels].concat()
}

fn valid_revision(revision: &str) -> bool {
    revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn metadata_prefix(scene: &str) -> String {
    format!("format_version=1\nscene={scene}\n{METADATA}")
}

fn validate_metadata(text: &str, scene: &str) -> io::Result<()> {
    if text
        .strip_prefix(&metadata_prefix(scene))
        .and_then(|rest| rest.strip_prefix("renderer_revision="))
        .and_then(|rest| rest.strip_suffix('\n'))
        .is_some_and(valid_revision)
    {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected cube golden metadata",
        ))
    }
}

fn compare_pixels(expected: &[u8], actual: &[u8], label: &str) -> io::Result<()> {
    if expected.len() != PIXELS * 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected cube pixel count",
        ));
    }
    let difference = compare::measure(expected, actual).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "cube golden dimensions differ")
    })?;
    if difference.passes(PIXELS) {
        return Ok(());
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let dir = std::env::temp_dir().join(format!(
        "mythraan-r3-diff-{}-{}",
        std::process::id(),
        stamp.as_nanos()
    ));
    outside_checkout(
        dir.parent()
            .ok_or_else(|| io::Error::other("missing artifact parent"))?,
    )?;
    fs::create_dir(&dir)?;
    fs::write(dir.join("expected.pam"), pam(expected))?;
    fs::write(dir.join("actual.pam"), pam(actual))?;
    let diff: Vec<_> = expected
        .as_chunks::<4>()
        .0
        .iter()
        .zip(actual.as_chunks::<4>().0)
        .flat_map(|(e, a)| {
            let d = (0..3).map(|i| e[i].abs_diff(a[i])).max().unwrap_or(0);
            [
                d.saturating_mul(16),
                0,
                if e[3] == a[3] { 0 } else { 255 },
                255,
            ]
        })
        .collect();
    fs::write(dir.join("diff.pam"), pam(&diff))?;
    Err(io::Error::other(format!(
        "{label} {difference:?}, artifacts at {}",
        dir.display()
    )))
}

fn outside_checkout(dir: &Path) -> io::Result<()> {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    if dir.canonicalize()?.starts_with(checkout) {
        return Err(io::Error::other(
            "golden artifacts must be outside the checkout",
        ));
    }
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn cube_matches_golden_in_both_triangle_orders() -> Result<(), Box<dyn std::error::Error>> {
    compare_reference(CubeMode::Debug, "cube", "cube-r3")
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn lit_cube_matches_golden_in_both_triangle_orders() -> Result<(), Box<dyn std::error::Error>> {
    compare_reference(CubeMode::Lit, "cube_lit", "cube-lit-r3.5")
}

fn compare_reference(
    mode: CubeMode,
    filename: &str,
    scene: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/r3");
    validate_metadata(
        &fs::read_to_string(root.join(format!("{filename}.meta")))?,
        scene,
    )?;
    let reference = fs::read(root.join(format!("{filename}.pam")))?;
    let expected = reference
        .strip_prefix(HEADER)
        .filter(|bytes| bytes.len() == PIXELS * 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid cube PAM reference"))?;
    let forward = block_on(render(mode, false))?;
    let reverse = block_on(render(mode, true))?;
    compare_pixels(expected, &forward, "reference vs forward")?;
    compare_pixels(expected, &reverse, "reference vs reversed")?;
    compare_pixels(&forward, &reverse, "forward vs reversed")?;
    Ok(())
}

#[test]
#[ignore = "requires a native Metal adapter and an external reference output directory"]
fn generate_cube_reference() -> Result<(), Box<dyn std::error::Error>> {
    generate_reference(CubeMode::Debug, "cube", "cube-r3")
}

#[test]
#[ignore = "requires a native Metal adapter and an external reference output directory"]
fn generate_lit_cube_reference() -> Result<(), Box<dyn std::error::Error>> {
    generate_reference(CubeMode::Lit, "cube_lit", "cube-lit-r3.5")
}

fn generate_reference(
    mode: CubeMode,
    filename: &str,
    scene: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::var_os("MYTHRAAN_R3_GOLDEN_DIR").ok_or_else(|| {
        io::Error::other("set MYTHRAAN_R3_GOLDEN_DIR to an existing external directory")
    })?;
    let dir = Path::new(&dir);
    outside_checkout(dir)?;
    let revision = std::env::var("MYTHRAAN_R3_GOLDEN_REVISION")?;
    let metadata = format!("{}renderer_revision={revision}\n", metadata_prefix(scene));
    validate_metadata(&metadata, scene)?;
    let forward = block_on(render(mode, false))?;
    let reverse = block_on(render(mode, true))?;
    compare_pixels(&forward, &reverse, "generated triangle order")?;
    let background = forward
        .get(..4)
        .ok_or_else(|| io::Error::other("missing background pixel"))?;
    let foreground = forward
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| *pixel != background)
        .count();
    if !(PIXELS / 50..PIXELS / 2).contains(&foreground) {
        return Err(
            io::Error::other(format!("unexpected cube coverage {foreground}/{PIXELS}")).into(),
        );
    }
    if matches!(mode, CubeMode::Lit) {
        for face in faces::fixture_faces(SIZE) {
            let (mean, count) = face.mean_rgb(forward.as_chunks::<4>().0, SIZE[0] as usize);
            println!(
                "{} mean RGB ({:.2}, {:.2}, {:.2}) from {count} interior pixels",
                face.label, mean[0], mean[1], mean[2]
            );
        }
    }
    fs::write(dir.join(format!("{filename}.pam")), pam(&forward))?;
    fs::write(dir.join(format!("{filename}.meta")), metadata)?;
    Ok(())
}

#[cfg(feature = "shader-hot-reload")]
#[test]
#[ignore = "requires a native Metal adapter"]
fn rejected_cube_shader_keeps_the_drawable_pipeline() -> Result<(), Box<dyn std::error::Error>> {
    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let target = gpu.create_readback_target(SIZE).await?;
        let mut cube = Cube::new(&mut gpu, ColorFormat::Rgba8Srgb, false, CubeMode::Debug).await?;
        cube.graph = cube.prepare_graph(&mut gpu, SIZE, TextureUse::COPY_SRC)?;
        let original = cube.capture(&mut gpu, &target, SIZE).await?;
        assert!(cube.reload(&mut gpu, "invalid shader").await.is_err());
        let kept = cube.capture(&mut gpu, &target, SIZE).await?;
        compare_pixels(&original, &kept, "rejected cube shader")?;
        let source = cube.active_source.replace("vec3f(0.05)", "vec3f(0.12)");
        cube.reload(&mut gpu, &source).await?;
        let updated = cube.capture(&mut gpu, &target, SIZE).await?;
        assert_ne!(original, updated);
        Ok(())
    })
}

#[test]
#[ignore = "requires a native Metal adapter"]
fn lit_cube_face_centers_match_cpu_lighting() -> Result<(), Box<dyn std::error::Error>> {
    let image = block_on(render(CubeMode::Lit, false))?;
    let pixels = image.as_chunks::<4>().0;
    assert_eq!(image.len(), PIXELS * 4);
    for face in faces::fixture_faces(SIZE) {
        let [x, y] = face.center_pixel();
        let width = SIZE[0] as usize;
        let actual = pixels[y * width + x];
        let expected = face.expected;
        assert_eq!(actual[3], expected[3], "face {} at ({x}, {y})", face.label);
        assert!(
            (0..3).all(|i| actual[i].abs_diff(expected[i]) <= 1),
            "face {} at ({x}, {y}): GPU {actual:?}, CPU {expected:?}",
            face.label
        );
    }
    Ok(())
}

#[cfg(feature = "shader-hot-reload")]
#[test]
#[ignore = "requires a native Metal adapter"]
fn rejected_lit_material_binding_keeps_the_drawable_pipeline()
-> Result<(), Box<dyn std::error::Error>> {
    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let target = gpu.create_readback_target(SIZE).await?;
        let mut cube = Cube::new(&mut gpu, ColorFormat::Rgba8Srgb, false, CubeMode::Lit).await?;
        cube.graph = cube.prepare_graph(&mut gpu, SIZE, TextureUse::COPY_SRC)?;
        let original = cube.capture(&mut gpu, &target, SIZE).await?;
        let active = cube.active_source.clone();
        let incompatible = active.replace("var<uniform> material", "var<storage, read> material");
        assert_ne!(active, incompatible);
        let module = gpu.create_shader(&incompatible).await?;
        gpu.destroy_shader(&module)?;

        let error = cube.reload(&mut gpu, &incompatible).await.unwrap_err();
        let GpuError::Backend(diagnostic) = error else {
            panic!("expected pipeline layout rejection, got {error:?}");
        };
        assert!(
            diagnostic.contains("group: 1, binding: 0"),
            "expected material binding rejection: {diagnostic}"
        );
        assert_eq!(cube.active_source, active);
        assert_eq!(cube.capture(&mut gpu, &target, SIZE).await?, original);

        let compatible = active.replace("material.base.rgb", "(0.8 * material.base.rgb)");
        assert_ne!(active, compatible);
        cube.reload(&mut gpu, &compatible).await?;
        assert_eq!(cube.active_source, compatible);
        assert_ne!(cube.capture(&mut gpu, &target, SIZE).await?, original);
        Ok(())
    })
}

#[path = "scene_golden.rs"]
mod scene;

#[path = "golden_shadow_sampling.rs"]
mod shadow_sampling;
