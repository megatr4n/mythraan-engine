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

    struct Startup {
        checked: bool,
    }

    impl ApplicationHandler for Startup {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let window = event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .unwrap();
            let mut renderer = block_on(Renderer::new_triangle(
                Arc::new(window),
                [0, 64],
                PresentMode::Vsync,
            ))
            .expect("a zero drawable must not prevent starting the triangle renderer");
            assert_eq!(renderer.draw([0.0; 4]).unwrap(), FrameOutcome::Deferred);
            renderer.resize([64, 64]).unwrap();
            renderer.draw([0.0; 4]).unwrap();
            self.checked = true;
            event_loop.exit();
        }

        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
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

    let mut test = Startup { checked: false };
    EventLoop::new().unwrap().run_app(&mut test).unwrap();
    assert!(test.checked);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
