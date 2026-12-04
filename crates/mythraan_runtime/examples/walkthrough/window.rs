use std::{
    error::Error,
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

use mythraan_ecs::{Schedule, World};
use mythraan_math::camera::Camera;
use mythraan_render::{
    FrameOutcome, PresentMode, Renderer,
    scene::{SceneOptions, SceneRenderer},
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

const SHADOW_DISTANCE: f64 = 16.0;
const RETRY_DELAY: Duration = Duration::from_millis(16);

pub(super) fn run() -> Result<(), Box<dyn Error>> {
    let mut app = App::default();
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

#[derive(Default)]
struct App {
    active: Option<Active>,
    error: Option<Box<dyn Error>>,
}

struct Active {
    window: Arc<Window>,
    renderer: Renderer<Window>,
    scene: SceneRenderer,
    world: World,
    motion: Schedule,
    previous_frame: Instant,
    camera: Camera,
    occluded: bool,
    retry_at: Option<Instant>,
}

impl Active {
    fn open(event_loop: &ActiveEventLoop) -> Result<Self, Box<dyn Error>> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("Mythraan Walkthrough")
                    .with_inner_size(PhysicalSize::new(960, 540)),
            )?,
        );
        let size = window.inner_size();
        let (mut world, resources) = super::scene::build()?;
        let motion = super::scene::motion(&mut world);
        let (renderer, scene) = block_on(async {
            let mut renderer = Renderer::new(
                Arc::clone(&window),
                [size.width, size.height],
                PresentMode::Vsync,
            )
            .await?;
            let mut scene = renderer.prepare_scene(resources).await?;
            renderer
                .enable_scene_shadows(&mut scene, SHADOW_DISTANCE, true)
                .await?;
            Ok::<_, mythraan_render::GpuError>((renderer, scene))
        })?;
        Ok(Self {
            window,
            renderer,
            scene,
            world,
            motion,
            previous_frame: Instant::now(),
            camera: super::scene::camera()?,
            occluded: false,
            retry_at: None,
        })
    }

    fn visible(&self) -> bool {
        let size = self.window.inner_size();
        !self.occluded
            && self.window.is_minimized() != Some(true)
            && size.width != 0
            && size.height != 0
    }

    fn draw(&mut self) -> Result<(), Box<dyn Error>> {
        let now = Instant::now();
        let elapsed = now
            .saturating_duration_since(std::mem::replace(&mut self.previous_frame, now))
            .as_secs_f32()
            .min(0.1);
        super::scene::advance(&mut self.world, &mut self.motion, elapsed)?;
        self.window.pre_present_notify();
        let (outcome, _, _) = block_on(self.renderer.draw_scene_timed(
            &mut self.scene,
            &self.world,
            self.camera,
            SceneOptions::default(),
        ))?;
        self.retry_at = match outcome {
            FrameOutcome::Presented => None,
            FrameOutcome::Deferred | FrameOutcome::Recreated => Some(Instant::now() + RETRY_DELAY),
        };
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.active.is_none() {
            match Active::open(event_loop) {
                Ok(window) => self.active = Some(window),
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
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
        let result = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                return;
            }
            WindowEvent::Occluded(occluded) => {
                active.occluded = occluded;
                Ok(())
            }
            WindowEvent::Resized(size) => active
                .renderer
                .resize([size.width, size.height])
                .map_err(Into::into),
            WindowEvent::RedrawRequested if active.visible() => active.draw(),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.error = Some(error);
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
        if let Some(active) = self.active.as_ref().filter(|active| active.visible()) {
            match active.retry_at {
                Some(retry_at) if retry_at > Instant::now() => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(retry_at));
                }
                _ => active.window.request_redraw(),
            }
        }
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWake(std::thread::Thread);
    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}
