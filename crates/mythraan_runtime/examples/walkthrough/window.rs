use std::{
    error::Error,
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

use mythraan_ecs::{Schedule, World};
use mythraan_math::{camera::Camera, glam::Vec2};
use mythraan_render::{
    FrameOutcome, PresentMode, Renderer,
    scene::{SceneOptions, SceneRenderer},
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use super::scene::Mode;

const SHADOW_DISTANCE: f64 = 16.0;
const RETRY_DELAY: Duration = Duration::from_millis(16);
const WALK_KEYS: [KeyCode; 6] = [
    KeyCode::KeyA,
    KeyCode::KeyD,
    KeyCode::KeyS,
    KeyCode::KeyW,
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
];

pub(super) fn run(mode: Mode, msaa4: bool) -> Result<(), Box<dyn Error>> {
    eprintln!(
        "Click to look around. WASD moves, Shift sprints, G toggles the grid, Esc releases the mouse."
    );
    let mut app = App {
        mode,
        msaa4,
        active: None,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct App {
    mode: Mode,
    msaa4: bool,
    active: Option<Active>,
    error: Option<Box<dyn Error>>,
}

struct Active {
    window: Arc<Window>,
    renderer: Renderer<Window>,
    scene: SceneRenderer,
    world: World,
    motion: Option<Schedule>,
    previous_frame: Instant,
    camera: Camera,
    captured: bool,
    keys: [bool; 6],
    look: Vec2,
    occluded: bool,
    retry_at: Option<Instant>,
}

impl Active {
    fn open(event_loop: &ActiveEventLoop, mode: Mode, msaa4: bool) -> Result<Self, Box<dyn Error>> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title(match mode {
                        Mode::Studio(_) => "Mythraan Viewport",
                        Mode::Courtyard => "Mythraan Walkthrough",
                    })
                    .with_inner_size(PhysicalSize::new(960, 540)),
            )?,
        );
        let size = window.inner_size();
        let (mut world, resources, camera) = mode.setup()?;
        let motion = matches!(mode, Mode::Courtyard).then(|| super::scene::motion(&mut world));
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
            if msaa4 {
                renderer
                    .enable_scene_editor_viewport_msaa4(&mut scene)
                    .await?;
            } else {
                renderer.enable_scene_editor_viewport(&mut scene).await?;
            }
            if let Mode::Studio(daylight) = mode {
                scene.set_editor_daylight(daylight.direction())?;
            }
            Ok::<_, mythraan_render::GpuError>((renderer, scene))
        })?;
        Ok(Self {
            window,
            renderer,
            scene,
            world,
            motion,
            previous_frame: Instant::now(),
            camera,
            captured: false,
            keys: [false; 6],
            look: Vec2::ZERO,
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
        if let Some(motion) = &mut self.motion {
            super::scene::advance(&mut self.world, motion, elapsed)?;
        }
        let [left, right, back, forward, _, _] = self.keys.map(i8::from);
        let movement = Vec2::new(f32::from(right - left), f32::from(forward - back));
        super::scene::walk(
            &mut self.camera,
            movement,
            std::mem::take(&mut self.look),
            elapsed,
            self.keys[4] || self.keys[5],
        );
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

    fn capture(&mut self, enabled: bool) {
        let result = if enabled {
            self.window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            self.window.set_cursor_grab(CursorGrabMode::None)
        };
        if let Err(error) = result {
            eprintln!("could not change walkthrough cursor capture: {error}");
            if enabled {
                return;
            }
        }
        self.window.set_cursor_visible(!enabled);
        self.captured = enabled;
        self.keys = [false; 6];
        self.look = Vec2::ZERO;
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if self.captured {
            self.capture(false);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.active.is_none() {
            match Active::open(event_loop, self.mode, self.msaa4) {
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

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && let Some(active) = self.active.as_mut().filter(|active| active.captured)
            && x.is_finite()
            && y.is_finite()
        {
            active.look += Vec2::new(x as f32, y as f32) * -0.002;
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
        let result = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                return;
            }
            WindowEvent::Occluded(occluded) => {
                active.occluded = occluded;
                Ok(())
            }
            WindowEvent::Focused(false) if active.captured => {
                active.capture(false);
                Ok(())
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !active.captured => {
                active.capture(true);
                Ok(())
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let pressed = event.state.is_pressed();
                if event.physical_key == PhysicalKey::Code(KeyCode::KeyG)
                    && pressed
                    && !event.repeat
                {
                    active.scene.toggle_editor_grid();
                } else if !active.captured {
                    return;
                } else if event.physical_key == PhysicalKey::Code(KeyCode::Escape) && pressed {
                    active.capture(false);
                } else if let Some(index) = WALK_KEYS
                    .iter()
                    .position(|key| event.physical_key == PhysicalKey::Code(*key))
                {
                    active.keys[index] = pressed;
                }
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
