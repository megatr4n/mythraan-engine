#![forbid(unsafe_code)]

//! Opt-in window regression. Add `--cube` or `--cube-lit` after `--ignored` for a cube mode. Run with `cargo test -p mythraan_runtime --test triangle_startup -- --ignored`.

#[cfg(target_os = "macos")]
fn main() {
    use std::{
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
        time::{Duration, Instant},
    };

    use mythraan_render::{FrameOutcome, PresentMode, Renderer};
    use winit::{
        application::ApplicationHandler,
        dpi::PhysicalSize,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
        window::{Window, WindowId},
    };

    if !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        return;
    }

    type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

    #[derive(Clone, Copy, Default)]
    enum Scene {
        #[default]
        Triangle,
        DebugCube,
        LitCube,
    }

    #[derive(Default)]
    struct Startup {
        active: Option<(Arc<Window>, Renderer<Window>, Instant)>,
        result: Option<TestResult<()>>,
        scene: Scene,
        resized_cube: bool,
    }

    impl ApplicationHandler for Startup {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            match open_and_resize(event_loop, self.scene) {
                Ok((window, renderer)) => {
                    self.active = Some((window, renderer, Instant::now() + Duration::from_secs(5)));
                }
                Err(error) => {
                    self.result = Some(Err(error));
                    event_loop.exit();
                }
            }
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            let Some((window, renderer, deadline)) = self
                .active
                .as_mut()
                .filter(|(window, _, _)| window.id() == id)
            else {
                return;
            };
            if !matches!(event, WindowEvent::RedrawRequested) {
                return;
            }
            let result: TestResult<()> = match renderer.draw([0.0; 4]) {
                Ok(FrameOutcome::Presented)
                    if !matches!(self.scene, Scene::Triangle) && !self.resized_cube =>
                {
                    self.resized_cube = true;
                    let _ = window.request_inner_size(PhysicalSize::new(96, 80));
                    if let Err(error) = renderer.resize([96, 80]) {
                        self.result = Some(Err(error.into()));
                        event_loop.exit();
                        return;
                    }
                    *deadline = Instant::now() + Duration::from_secs(5);
                    window.request_redraw();
                    return;
                }
                Ok(FrameOutcome::Presented) => {
                    #[cfg(feature = "shader-hot-reload")]
                    {
                        check_shader_reattachment(renderer, self.scene)
                    }
                    #[cfg(not(feature = "shader-hot-reload"))]
                    {
                        Ok(())
                    }
                }
                Ok(FrameOutcome::Deferred | FrameOutcome::Recreated) => return,
                Err(error) => Err(error.into()),
            };
            self.result = Some(result);
            event_loop.exit();
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            if self.result.is_none()
                && let Some((window, _, deadline)) = &self.active
            {
                let now = Instant::now();
                if now >= *deadline {
                    self.result = Some(Err(std::io::Error::other(if self.resized_cube {
                        "expected a presented cube frame at 96x80"
                    } else {
                        "expected a presented frame at 64x64"
                    })
                    .into()));
                    event_loop.exit();
                } else {
                    window.request_redraw();
                    event_loop
                        .set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(16)));
                }
            }
        }
    }

    fn open_and_resize(
        event_loop: &ActiveEventLoop,
        scene: Scene,
    ) -> TestResult<(Arc<Window>, Renderer<Window>)> {
        let window = Arc::new(event_loop.create_window(
            Window::default_attributes().with_inner_size(PhysicalSize::new(64, 64)),
        )?);
        let mut renderer = block_on(async {
            match scene {
                Scene::Triangle => {
                    Renderer::new_triangle(Arc::clone(&window), [0, 64], PresentMode::Vsync).await
                }
                Scene::DebugCube => {
                    Renderer::new_cube(Arc::clone(&window), [0, 64], PresentMode::Vsync).await
                }
                Scene::LitCube => {
                    Renderer::new_lit_cube(Arc::clone(&window), [0, 64], PresentMode::Vsync).await
                }
            }
        })?;
        if renderer.draw([0.0; 4])? != FrameOutcome::Deferred {
            return Err(std::io::Error::other("a zero drawable must defer rendering").into());
        }
        renderer.resize([64, 64])?;
        let report = renderer.adapter_report()?;
        assert!(report.starts_with("adapter="));
        assert!(report.contains("backend=Metal"));
        assert!(report.contains("surface_format="));
        assert!(report.contains("vsync_supported=true"));
        Ok((window, renderer))
    }

    #[cfg(feature = "shader-hot-reload")]
    fn check_shader_reattachment(
        renderer: &mut Renderer<Window>,
        scene: Scene,
    ) -> Result<(), Box<dyn std::error::Error>> {
        use std::{
            fs, io,
            path::PathBuf,
            time::{SystemTime, UNIX_EPOCH},
        };

        struct ShaderDirectories(PathBuf);
        impl Drop for ShaderDirectories {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!(
            "mythraan-shader-reattachment-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&root)?;
        let root = ShaderDirectories(root);
        let modified_dir = root.0.join("modified");
        let original_dir = root.0.join("original");
        fs::create_dir(&modified_dir)?;
        fs::create_dir(&original_dir)?;
        let (filename, embedded, before, after) = match scene {
            Scene::Triangle => (
                "triangle.wgsl",
                include_str!("../../mythraan_render/shaders/triangle.wgsl"),
                "0.09, 0.80, 0.56",
                "0.80, 0.09, 0.56",
            ),
            Scene::DebugCube => (
                "cube.wgsl",
                include_str!("../../mythraan_render/shaders/cube.wgsl"),
                "vec3f(0.05)",
                "vec3f(0.08)",
            ),
            Scene::LitCube => (
                "cube_lit.wgsl",
                include_str!("../../mythraan_render/shaders/cube_lit.wgsl"),
                "material.base.rgb",
                "(0.8 * material.base.rgb)",
            ),
        };
        let modified = embedded.replace(before, after);
        assert_ne!(embedded, modified);
        fs::write(modified_dir.join(filename), &modified)?;
        fs::write(original_dir.join(filename), embedded)?;

        renderer.watch_scene_shader(&modified_dir)?;
        let source = renderer
            .poll_scene_shader()?
            .filter(|source| source == &modified)
            .ok_or_else(|| io::Error::other("missing modified shader on first attach"))?;
        block_on(renderer.reload_scene_shader(&source))?;

        renderer.watch_scene_shader(&original_dir)?;
        let source = renderer
            .poll_scene_shader()?
            .filter(|source| source == embedded)
            .ok_or_else(|| {
                io::Error::other("embedded shader suppressed after reattaching watcher")
            })?;
        block_on(renderer.reload_scene_shader(&source))?;
        assert!(renderer.poll_scene_shader()?.is_none());

        block_on(renderer.reload_scene_shader(&modified))?;
        let staged = root.0.join("restore.wgsl");
        fs::write(&staged, embedded)?;
        fs::rename(staged, original_dir.join(filename))?;

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(source) = renderer.poll_scene_shader()? {
                assert_eq!(source, embedded);
                block_on(renderer.reload_scene_shader(&source))?;
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(
                    "watcher suppressed the embedded shader after a direct reload",
                )
                .into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        struct ThreadWake(thread::Thread);
        impl Wake for ThreadWake {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }

        let mut future = pin!(future);
        let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
        let mut context = Context::from_waker(&waker);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => thread::park(),
            }
        }
    }

    let scene = std::env::args().find_map(|arg| match arg.as_str() {
        "--cube" => Some(Scene::DebugCube),
        "--cube-lit" => Some(Scene::LitCube),
        _ => None,
    });
    let mut test = Startup {
        scene: scene.unwrap_or_default(),
        ..Default::default()
    };
    EventLoop::new().unwrap().run_app(&mut test).unwrap();
    test.result
        .expect("window test must run")
        .expect("triangle startup or shader reload failed");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
