use std::time::Instant;

use mythraan_render::Renderer;
use winit::{
    event::KeyEvent,
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window},
};

pub(super) struct CubeInput {
    captured: bool,
    held: [bool; 4],
    mouse: [f64; 2],
    previous: Instant,
}

impl CubeInput {
    pub(super) fn new() -> Self {
        Self {
            captured: false,
            held: [false; 4],
            mouse: [0.0; 2],
            previous: Instant::now(),
        }
    }

    pub(super) fn key(&mut self, window: &Window, event: KeyEvent) {
        let pressed = event.state.is_pressed();
        match event.physical_key {
            PhysicalKey::Code(KeyCode::Escape) if pressed && !event.repeat => {
                if self.captured {
                    self.release(window);
                } else {
                    match window
                        .set_cursor_grab(CursorGrabMode::Locked)
                        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                    {
                        Ok(()) => {
                            self.mouse = [0.0; 2];
                            self.captured = true;
                            window.set_cursor_visible(false);
                        }
                        Err(error) => {
                            eprintln!("could not capture the cube camera cursor: {error}")
                        }
                    }
                }
            }
            PhysicalKey::Code(KeyCode::KeyA) => self.held[0] = pressed,
            PhysicalKey::Code(KeyCode::KeyD) => self.held[1] = pressed,
            PhysicalKey::Code(KeyCode::KeyS) => self.held[2] = pressed,
            PhysicalKey::Code(KeyCode::KeyW) => self.held[3] = pressed,
            _ => {}
        }
    }

    pub(super) fn release(&mut self, window: &Window) {
        if self.captured {
            if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
                eprintln!("could not release the cube camera cursor: {error}");
            }
            window.set_cursor_visible(true);
        }
        self.captured = false;
        self.held = [false; 4];
        self.mouse = [0.0; 2];
        self.previous = Instant::now();
    }

    pub(super) fn motion(&mut self, (x, y): (f64, f64)) {
        if self.captured && x.is_finite() && y.is_finite() {
            self.mouse[0] += x;
            self.mouse[1] += y;
        }
    }

    pub(super) fn apply(&mut self, renderer: &mut Renderer<Window>, now: Instant) {
        let elapsed = now.saturating_duration_since(std::mem::replace(&mut self.previous, now));
        let [left, right, back, forward] = self.held.map(i8::from);
        let [x, y] = std::mem::take(&mut self.mouse);
        let look = [x, y].map(|delta| (delta * -0.002) as f32);
        renderer.step_cube_camera(
            [f32::from(right - left), f32::from(forward - back)],
            look,
            elapsed.as_secs_f32(),
        );
    }
}
