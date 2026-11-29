#![forbid(unsafe_code)]

//! Opt-in window regression. Run with `cargo test -p mythraan_runtime --test triangle_startup -- --ignored`.

#[cfg(target_os = "macos")]
fn main() {
    use std::{
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
    };

    use mythraan_render::{FrameOutcome, PresentMode, Renderer};
    use winit::{
        application::ApplicationHandler,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, EventLoop},
        window::{Window, WindowId},
    };

    if !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        return;
    }

    #[derive(Default)]
    struct Startup {
        result: Option<Result<(), Box<dyn std::error::Error>>>,
    }

    impl ApplicationHandler for Startup {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.result = Some(check_startup(event_loop));
            event_loop.exit();
        }

        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }

    fn check_startup(event_loop: &ActiveEventLoop) -> Result<(), Box<dyn std::error::Error>> {
        let window = event_loop.create_window(Window::default_attributes().with_visible(false))?;
        let mut renderer = block_on(Renderer::new_triangle(
            Arc::new(window),
            [0, 64],
            PresentMode::Vsync,
        ))?;
        if renderer.draw([0.0; 4])? != FrameOutcome::Deferred {
            return Err(std::io::Error::other("a zero drawable must defer rendering").into());
        }
        renderer.resize([64, 64])?;
        let outcome = renderer.draw([0.0; 4])?;
        if outcome != FrameOutcome::Presented {
            return Err(std::io::Error::other(format!(
                "expected a presented frame after resize, got {outcome:?}"
            ))
            .into());
        }
        #[cfg(feature = "shader-hot-reload")]
        check_shader_reattachment(&mut renderer)?;
        Ok(())
    }

    #[cfg(feature = "shader-hot-reload")]
    fn check_shader_reattachment(
        renderer: &mut Renderer<Window>,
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
        let embedded = include_str!("../../mythraan_render/shaders/triangle.wgsl");
        let modified = embedded.replace("0.09, 0.80, 0.56", "0.80, 0.09, 0.56");
        fs::write(modified_dir.join("triangle.wgsl"), &modified)?;
        fs::write(original_dir.join("triangle.wgsl"), embedded)?;

        renderer.watch_triangle_shader(&modified_dir)?;
        let source = renderer
            .poll_triangle_shader()?
            .filter(|source| source == &modified)
            .ok_or_else(|| io::Error::other("missing modified shader on first attach"))?;
        block_on(renderer.reload_triangle_shader(&source))?;

        renderer.watch_triangle_shader(&original_dir)?;
        let source = renderer
            .poll_triangle_shader()?
            .filter(|source| source == embedded)
            .ok_or_else(|| {
                io::Error::other("embedded shader suppressed after reattaching watcher")
            })?;
        block_on(renderer.reload_triangle_shader(&source))?;
        assert!(renderer.poll_triangle_shader()?.is_none());

        block_on(renderer.reload_triangle_shader(&modified))?;
        let staged = root.0.join("restore.wgsl");
        fs::write(&staged, embedded)?;
        fs::rename(staged, original_dir.join("triangle.wgsl"))?;

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(source) = renderer.poll_triangle_shader()? {
                assert_eq!(source, embedded);
                block_on(renderer.reload_triangle_shader(&source))?;
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::other(
                    "watcher suppressed the embedded shader after a direct reload",
                )
                .into());
            }
            thread::sleep(std::time::Duration::from_millis(10));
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

    let mut test = Startup::default();
    EventLoop::new().unwrap().run_app(&mut test).unwrap();
    test.result
        .expect("window test must run")
        .expect("triangle startup or shader reload failed");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
