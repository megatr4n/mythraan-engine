use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use mythraan_render::{FrameOutcome, PresentMode, Renderer};

#[path = "window/cube_input.rs"]
mod cube_input;
use cube_input::CubeInput;

#[path = "window/timing.rs"]
pub(crate) mod timing;
use timing::Timing;

#[path = "window/test_scene.rs"]
mod test_scene;
pub use test_scene::GridSettings;
use test_scene::TestScene;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

const RETRY_DELAY: Duration = Duration::from_millis(16);
const CLEAR_COLOR: [f64; 4] = [0.04, 0.09, 0.18, 1.0];

/// Runs the native window event loop on the calling main thread.
pub fn run(settings: WindowSettings) -> Result<(), WindowError> {
    run_measured(settings, MeasurementOptions::default())
}

/// Runs the window event loop with optional benchmark instrumentation.
pub fn run_measured(
    settings: WindowSettings,
    measurements: MeasurementOptions,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::Empty, None)
}

/// Runs the verification triangle with the same frame measurement path.
pub fn run_triangle(
    settings: WindowSettings,
    measurements: MeasurementOptions,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::Triangle, None)
}

/// Runs the triangle with a development shader watcher.
#[cfg(feature = "shader-hot-reload")]
pub fn run_triangle_watched(
    settings: WindowSettings,
    measurements: MeasurementOptions,
    directory: PathBuf,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::Triangle, Some(directory))
}

/// Runs the indexed verification cube on the native window.
pub fn run_cube(
    settings: WindowSettings,
    measurements: MeasurementOptions,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::Cube, None)
}

/// Runs the cube while watching its WGSL in the supplied directory.
#[cfg(feature = "shader-hot-reload")]
pub fn run_cube_watched(
    settings: WindowSettings,
    measurements: MeasurementOptions,
    directory: PathBuf,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::Cube, Some(directory))
}

/// Runs the lit cube on a window with an sRGB surface.
pub fn run_lit_cube(
    settings: WindowSettings,
    measurements: MeasurementOptions,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::LitCube, None)
}

/// Runs the lit cube while watching `cube_lit.wgsl` in the supplied directory.
#[cfg(feature = "shader-hot-reload")]
pub fn run_lit_cube_watched(
    settings: WindowSettings,
    measurements: MeasurementOptions,
    directory: PathBuf,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::LitCube, Some(directory))
}

/// Runs the ECS demo grid through the instanced renderer.
pub fn run_grid(
    settings: WindowSettings,
    measurements: MeasurementOptions,
    grid: GridSettings,
) -> Result<(), WindowError> {
    run_window(settings, measurements, Scene::Grid(grid), None)
}

#[derive(Clone, Copy)]
enum Scene {
    Empty,
    Triangle,
    Cube,
    LitCube,
    Grid(GridSettings),
}

fn run_window(
    settings: WindowSettings,
    measurements: MeasurementOptions,
    scene: Scene,
    shader_directory: Option<PathBuf>,
) -> Result<(), WindowError> {
    #[cfg(not(feature = "shader-hot-reload"))]
    let _ = shader_directory;
    if (measurements.trace.is_some() || measurements.gpu_completion) && !settings.benchmark {
        return Err(WindowError::MeasurementsRequireBenchmark);
    }
    let event_loop = EventLoop::new().map_err(|error| WindowError::EventLoop(error.to_string()))?;
    let mut app = WindowApp {
        settings,
        measurements,
        scene,
        #[cfg(feature = "shader-hot-reload")]
        shader_directory,
        active: None,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| WindowError::EventLoop(error.to_string()))?;
    app.error.map_or(Ok(()), Err)
}

struct WindowApp {
    settings: WindowSettings,
    measurements: MeasurementOptions,
    scene: Scene,
    #[cfg(feature = "shader-hot-reload")]
    shader_directory: Option<PathBuf>,
    active: Option<ActiveWindow>,
    error: Option<WindowError>,
}

impl WindowApp {
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: impl Into<WindowError>) {
        self.error = Some(error.into());
        event_loop.exit();
    }

    fn open(&self, event_loop: &ActiveEventLoop) -> Result<ActiveWindow, WindowError> {
        let attributes = Window::default_attributes()
            .with_title(match self.scene {
                Scene::Empty => "Mythraan",
                Scene::Triangle => "Mythraan Triangle",
                Scene::Cube => "Mythraan Cube (Diagnostic)",
                Scene::LitCube => "Mythraan Cube",
                Scene::Grid(_) => "Mythraan Scene",
            })
            .with_inner_size(PhysicalSize::new(960, 540));
        let window = event_loop
            .create_window(attributes)
            .map_err(|error| WindowError::Window(error.to_string()))?;
        let window = Arc::new(window);
        let size = window.inner_size();
        let mode = if self.settings.no_vsync {
            PresentMode::Immediate
        } else {
            PresentMode::Vsync
        };
        let extent = [size.width, size.height];
        let mut renderer = block_on(async {
            match self.scene {
                Scene::Empty | Scene::Grid(_) => {
                    Renderer::new(Arc::clone(&window), extent, mode).await
                }
                Scene::Triangle => Renderer::new_triangle(Arc::clone(&window), extent, mode).await,
                Scene::Cube => Renderer::new_cube(Arc::clone(&window), extent, mode).await,
                Scene::LitCube => Renderer::new_lit_cube(Arc::clone(&window), extent, mode).await,
            }
        })?;
        #[cfg(feature = "shader-hot-reload")]
        {
            if let Some(directory) = &self.shader_directory {
                renderer
                    .watch_scene_shader(directory)
                    .map_err(WindowError::ShaderWatch)?;
            }
        }
        let grid = if let Scene::Grid(settings) = self.scene {
            Some(block_on(TestScene::new(&mut renderer, settings))?)
        } else {
            None
        };
        if self.settings.benchmark {
            eprintln!("{}", renderer.adapter_report()?);
        }
        eprintln!("drawable={}x{} present={mode:?}", size.width, size.height);
        Ok(ActiveWindow {
            window,
            renderer,
            grid,
            waker: frame_waker(),
            occluded: false,
            cube_input: (matches!(self.scene, Scene::Cube | Scene::LitCube)
                && !self.settings.benchmark)
                .then(CubeInput::new),
            retry_at: None,
            timing: Timing::new(self.settings.benchmark, self.measurements.trace.clone()),
        })
    }
}

impl ApplicationHandler for WindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.active.is_none() {
            match self.open(event_loop) {
                Ok(window) => self.active = Some(window),
                Err(error) => self.fail(event_loop, error),
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(mut active) = self.active.take()
            && let Some(input) = &mut active.cube_input
        {
            input.release(&active.window);
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && let Some(input) = self
                .active
                .as_mut()
                .and_then(|active| active.cube_input.as_mut())
        {
            input.motion(delta);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|active| active.window.id() == id)
        else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                if let Some(input) = &mut active.cube_input {
                    input.release(&active.window);
                }
                event_loop.exit();
            }
            WindowEvent::Focused(false) => {
                if let Some(input) = &mut active.cube_input {
                    input.release(&active.window);
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                if let Some(input) = &mut active.cube_input {
                    input.key(&active.window, event);
                }
            }
            WindowEvent::Resized(size) => {
                if let Err(error) = active.renderer.resize([size.width, size.height]) {
                    self.fail(event_loop, error);
                }
            }
            WindowEvent::Occluded(occluded) => active.occluded = occluded,
            WindowEvent::RedrawRequested => {
                if !active.visible() {
                    return;
                }
                let started = Instant::now();
                if let Some(input) = &mut active.cube_input {
                    input.apply(&mut active.renderer, started);
                }
                #[cfg(feature = "shader-hot-reload")]
                let reload = if self.shader_directory.is_some() {
                    active.reload_shader()
                } else {
                    None
                };
                #[cfg(not(feature = "shader-hot-reload"))]
                let reload = None;
                active.window.pre_present_notify();
                let (draw, scene_stats) = if let Some(grid) = &mut active.grid {
                    let motion = match grid.update() {
                        Ok(motion) => motion,
                        Err(error) => {
                            self.fail(event_loop, error);
                            return;
                        }
                    };
                    let options = mythraan_render::scene::SceneOptions {
                        measure_completion: self.measurements.gpu_completion,
                        partial_uploads: grid.partial_uploads,
                        stable_instance_order: motion.changed != 0,
                        cull: true,
                    };
                    match poll_to_ready(
                        &active.waker,
                        active.renderer.draw_scene_timed(
                            &mut grid.scene,
                            &grid.world,
                            grid.camera,
                            options,
                        ),
                    ) {
                        Ok((outcome, timing, stats)) => (
                            Ok((outcome, timing)),
                            Some(timing::SceneTrace { stats, motion }),
                        ),
                        Err(error) => (Err(error), None),
                    }
                } else {
                    (
                        active
                            .renderer
                            .draw_timed(CLEAR_COLOR, self.measurements.gpu_completion),
                        None,
                    )
                };
                #[cfg(feature = "shader-hot-reload")]
                if reload.is_some() && !matches!(draw, Ok((FrameOutcome::Presented, Some(_)))) {
                    eprintln!(
                        "shader_reload_untraced_frame_cpu_ms={:.4} draw={draw:?}",
                        started.elapsed().as_secs_f64() * 1_000.0,
                    );
                }
                match draw {
                    Ok((FrameOutcome::Presented, Some(phases))) => {
                        let finished = Instant::now();
                        match active.timing.presented(
                            finished,
                            finished.duration_since(started),
                            phases,
                            reload,
                            scene_stats,
                        ) {
                            Ok(true) => event_loop.exit(),
                            Ok(false) => {}
                            Err(error) => self.fail(event_loop, error),
                        }
                    }
                    Ok((FrameOutcome::Deferred | FrameOutcome::Recreated, _)) => {
                        active.retry_at = Some(Instant::now() + RETRY_DELAY);
                    }
                    Ok((FrameOutcome::Presented, None)) => {}
                    Err(error) => self.fail(event_loop, error),
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
        if let Some(active) = &mut self.active
            && active.visible()
        {
            match active.retry_at {
                Some(retry_at) if retry_at > Instant::now() => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(retry_at));
                }
                _ => {
                    active.retry_at = None;
                    active.window.request_redraw();
                }
            }
        }
    }
}

struct ActiveWindow {
    window: Arc<Window>,
    renderer: Renderer<Window>,
    grid: Option<TestScene>,
    waker: std::task::Waker,
    occluded: bool,
    cube_input: Option<CubeInput>,
    retry_at: Option<Instant>,
    timing: Timing,
}

impl ActiveWindow {
    #[cfg(feature = "shader-hot-reload")]
    fn reload_shader(&mut self) -> Option<timing::ReloadTiming> {
        match self.renderer.poll_scene_shader() {
            Ok(Some(source)) => {
                let started = Instant::now();
                let result = block_on(self.renderer.reload_scene_shader(&source));
                let duration = started.elapsed();
                let elapsed_ms = duration.as_secs_f64() * 1_000.0;
                let applied = result.is_ok();
                match result {
                    Ok(()) => eprintln!("shader_reload_ms={elapsed_ms:.4} status=ok"),
                    Err(error) => {
                        eprintln!("shader_reload_ms={elapsed_ms:.4} status=rejected {error}")
                    }
                }
                Some(timing::ReloadTiming { duration, applied })
            }
            Ok(None) => None,
            Err(error) => {
                eprintln!("shader_watch_error={error}");
                None
            }
        }
    }

    fn visible(&self) -> bool {
        let size = self.window.inner_size();
        !self.occluded
            && self.window.is_minimized() != Some(true)
            && size.width != 0
            && size.height != 0
    }
}
/// Presentation and sampling options for the empty frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowSettings {
    /// Disable display synchronization for measurement.
    pub no_vsync: bool,
    /// Warm up, collect a fixed-duration sample, then exit.
    pub benchmark: bool,
}

/// Optional instrumentation for an empty-frame benchmark.
#[derive(Clone, Debug, Default)]
pub struct MeasurementOptions {
    /// Destination of the per-frame CSV, written after the sample completes.
    ///
    /// Presented frames that compiled a shader include the reload duration and status.
    pub trace: Option<PathBuf>,
    /// Wait after each submit to estimate GPU execution latency.
    pub gpu_completion: bool,
}

/// Failure to start or run a windowed renderer.
#[derive(Debug, thiserror::Error)]
pub enum WindowError {
    /// The OS event loop could not be started or run.
    #[error("window event loop failed: {0}")]
    EventLoop(String),
    /// The OS rejected window creation.
    #[error("window creation failed: {0}")]
    Window(String),
    /// Detailed measurement options only apply during a benchmark.
    #[error("frame measurement options require --benchmark")]
    MeasurementsRequireBenchmark,
    /// The benchmark could not write its measurement trace.
    #[error("could not write the frame benchmark trace: {0}")]
    Trace(#[from] std::io::Error),
    /// The development shader directory could not be watched.
    #[cfg(feature = "shader-hot-reload")]
    #[error("could not watch scene shader: {0}")]
    ShaderWatch(#[source] std::io::Error),
    /// The grid could not construct or update its ECS scene.
    #[error("grid scene error: {0}")]
    Scene(String),
    /// The GPU renderer could not complete an operation.
    #[error(transparent)]
    Gpu(#[from] mythraan_render::GpuError),
}

struct ThreadWake(std::thread::Thread);

impl std::task::Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn frame_waker() -> std::task::Waker {
    std::task::Waker::from(Arc::new(ThreadWake(std::thread::current())))
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    poll_to_ready(&frame_waker(), future)
}

fn poll_to_ready<F: std::future::Future>(waker: &std::task::Waker, future: F) -> F::Output {
    use std::task::{Context, Poll};
    let mut context = Context::from_waker(waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}
