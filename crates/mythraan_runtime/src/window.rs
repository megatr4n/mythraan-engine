use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use mythraan_render::{FrameOutcome, PresentMode, Renderer};

use crate::FrameStats;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

const RETRY_DELAY: Duration = Duration::from_millis(16);
const CLEAR_COLOR: [f64; 4] = [0.04, 0.09, 0.18, 1.0];

/// Runs the native window event loop on the calling main thread.
pub fn run(settings: WindowSettings) -> Result<(), WindowError> {
    let event_loop = EventLoop::new().map_err(|error| WindowError::EventLoop(error.to_string()))?;
    let mut app = WindowApp {
        settings,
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
            .with_title("Mythraan")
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
        let renderer = block_on(Renderer::new(
            Arc::clone(&window),
            [size.width, size.height],
            mode,
        ))?;
        eprintln!("drawable={}x{} present={mode:?}", size.width, size.height);
        Ok(ActiveWindow {
            window,
            renderer,
            occluded: false,
            retry_at: None,
            timing: Timing::new(),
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
        self.active = None;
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
            WindowEvent::CloseRequested => event_loop.exit(),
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
                active.window.pre_present_notify();
                match active.renderer.draw(CLEAR_COLOR) {
                    Ok(FrameOutcome::Presented) => active.timing.presented(started.elapsed()),
                    Ok(FrameOutcome::Deferred | FrameOutcome::Recreated) => {
                        active.retry_at = Some(Instant::now() + RETRY_DELAY);
                    }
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
    occluded: bool,
    retry_at: Option<Instant>,
    timing: Timing,
}

impl ActiveWindow {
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

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};

    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}

struct Timing {
    interval_start: Instant,
    interval: FrameStats,
    total_frames: u64,
}

impl Timing {
    fn new() -> Self {
        Self {
            interval_start: Instant::now(),
            interval: FrameStats::default(),
            total_frames: 0,
        }
    }

    fn presented(&mut self, duration: Duration) {
        let finished = Instant::now();
        self.total_frames += 1;
        self.interval.record(duration);
        if finished.duration_since(self.interval_start) >= Duration::from_secs(1) {
            if let Some(summary) = self.interval.take_summary() {
                eprintln!(
                    "frames={} total={} fps={:.1} CPU mean={:.3}ms p95={:.3}ms p99={:.3}ms",
                    summary.count,
                    self.total_frames,
                    summary.count as f64
                        / finished.duration_since(self.interval_start).as_secs_f64(),
                    millis(summary.mean),
                    millis(summary.p95),
                    millis(summary.p99),
                );
            }
            self.interval_start = finished;
        }
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}
