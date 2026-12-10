use std::time::{Duration, Instant};

use mythraan_render::PixelRect;
use winit::{
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    keyboard::{Key, KeyCode, NamedKey},
    window::CursorIcon,
};

use crate::{StudioCursor, StudioEvent, StudioKey, StudioModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WalkShortcut {
    Enter,
    Exit,
}

pub(super) struct Events {
    pub(super) pending: Vec<StudioEvent>,
    pub(super) viewport: Option<PixelRect>,
    pub(super) wants_keyboard: bool,
    pub(super) modifiers: StudioModifiers,
    pub(super) focused: bool,
    pointer: Option<[f32; 2]>,
    looking: bool,
}

impl Default for Events {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            viewport: None,
            wants_keyboard: false,
            modifiers: StudioModifiers::default(),
            focused: true,
            pointer: None,
            looking: false,
        }
    }
}

impl Events {
    pub(super) fn pointer_is_in_viewport(&self) -> bool {
        self.pointer
            .zip(self.viewport)
            .is_some_and(|(point, rect)| {
                (0..2).all(|axis| {
                    let origin = rect.origin[axis] as f32;
                    point[axis] >= origin && point[axis] < origin + rect.size[axis] as f32
                })
            })
    }

    pub(super) fn camera_allowed(&self) -> bool {
        self.focused && !self.wants_keyboard && self.pointer_is_in_viewport()
    }

    pub(super) fn walk_shortcut(
        &self,
        key: KeyCode,
        pressed: bool,
        repeat: bool,
        walking: bool,
    ) -> Option<WalkShortcut> {
        if !self.focused || !pressed || repeat {
            return None;
        }
        match key {
            KeyCode::F6 if self.camera_allowed() => Some(if walking {
                WalkShortcut::Exit
            } else {
                WalkShortcut::Enter
            }),
            KeyCode::Escape if walking => Some(WalkShortcut::Exit),
            _ => None,
        }
    }

    pub(super) fn set_looking(&mut self, pressed: bool) {
        let looking = pressed && self.camera_allowed();
        if looking && !self.looking {
            self.pending.push(StudioEvent::CameraCapture);
        }
        self.looking = looking;
    }

    pub(super) fn camera_delta(&self, previous: Option<[f32; 2]>) -> [f32; 2] {
        if self.looking
            && self.camera_allowed()
            && let Some(([x, y], [old_x, old_y])) = self.pointer.zip(previous)
        {
            [x - old_x, y - old_y]
        } else {
            [0.0; 2]
        }
    }

    pub(super) const fn pointer(&self) -> Option<[f32; 2]> {
        self.pointer
    }

    pub(super) fn collect(&mut self, event: &WindowEvent) {
        let next = match event {
            WindowEvent::CursorMoved { position, .. } => {
                let position = [position.x as f32, position.y as f32];
                self.pointer = Some(position);
                Some(StudioEvent::Pointer(position))
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                Some(StudioEvent::PointerGone)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self
                .pointer
                .filter(|_| !self.looking || !state.is_pressed())
                .map(|position| StudioEvent::Primary(position, *state == ElementState::Pressed)),
            WindowEvent::MouseWheel { delta, .. } => {
                let (delta, lines) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => ([*x, *y], true),
                    MouseScrollDelta::PixelDelta(point) => {
                        ([point.x as f32, point.y as f32], false)
                    }
                };
                Some(StudioEvent::Scroll(delta, lines))
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.modifiers = StudioModifiers {
                    shift: state.shift_key(),
                    control: state.control_key(),
                    alt: state.alt_key(),
                    command: state.super_key(),
                };
                Some(StudioEvent::Modifiers(self.modifiers))
            }
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                if !focused {
                    self.pointer = None;
                }
                Some(StudioEvent::Focus(*focused))
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let down = event.state == ElementState::Pressed;
                if let Some(key) = key(&event.logical_key) {
                    self.pending.push(StudioEvent::Key(key, down, event.repeat));
                }
                event
                    .text
                    .as_ref()
                    .filter(|text| {
                        down && !self.modifiers.command
                            && !self.modifiers.control
                            && text.chars().all(|c| !c.is_control())
                    })
                    .map(|text| StudioEvent::Text(text.to_string()))
            }
            _ => None,
        };
        self.pending.extend(next);
    }
}

fn key(key: &Key) -> Option<StudioKey> {
    Some(match key {
        Key::Named(NamedKey::Enter) => StudioKey::Enter,
        Key::Named(NamedKey::Escape) => StudioKey::Escape,
        Key::Named(NamedKey::Tab) => StudioKey::Tab,
        Key::Named(NamedKey::Backspace) => StudioKey::Backspace,
        Key::Named(NamedKey::Delete) => StudioKey::Delete,
        Key::Named(NamedKey::Home) => StudioKey::Home,
        Key::Named(NamedKey::End) => StudioKey::End,
        Key::Named(NamedKey::ArrowLeft) => StudioKey::Left,
        Key::Named(NamedKey::ArrowRight) => StudioKey::Right,
        Key::Named(NamedKey::ArrowUp) => StudioKey::Up,
        Key::Named(NamedKey::ArrowDown) => StudioKey::Down,
        Key::Character(letter) if letter.eq_ignore_ascii_case("a") => StudioKey::A,
        Key::Character(letter) if letter.eq_ignore_ascii_case("z") => StudioKey::Z,
        _ => return None,
    })
}

pub(super) fn cursor(cursor: StudioCursor) -> CursorIcon {
    match cursor {
        StudioCursor::Default => CursorIcon::Default,
        StudioCursor::Hand => CursorIcon::Pointer,
        StudioCursor::Text => CursorIcon::Text,
        StudioCursor::Resize => CursorIcon::EwResize,
    }
}

#[derive(Default)]
pub(super) struct Fps {
    start: Option<Instant>,
    frames: u32,
    pub(super) value: Option<f64>,
}

impl Fps {
    pub(super) fn presented(&mut self, now: Instant) {
        let start = *self.start.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= Duration::from_secs(1) {
            self.value = Some(f64::from(self.frames) / elapsed.as_secs_f64());
            self.frames = 0;
            self.start = Some(now);
        }
        self.frames += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_letter_accepts_shifted_and_unshifted_input() {
        for letter in ["z", "Z"] {
            assert!(matches!(
                key(&Key::Character(letter.into())),
                Some(StudioKey::Z)
            ));
        }
    }

    #[test]
    fn capture_respects_the_center_view_and_exclusive_edges() {
        let mut events = Events {
            viewport: Some(PixelRect {
                origin: [120, 32],
                size: [480, 440],
            }),
            pointer: Some([119.9, 92.0]),
            ..Events::default()
        };
        assert!(!events.pointer_is_in_viewport());
        events.pointer = Some([120.0, 32.0]);
        assert!(events.pointer_is_in_viewport());
        events.pointer = Some([600.0, 100.0]);
        assert!(!events.pointer_is_in_viewport());
    }

    #[test]
    fn editor_camera_owns_input_only_during_viewport_hover_and_focus() {
        let viewport = PixelRect {
            origin: [240, 36],
            size: [900, 840],
        };
        let mut events = Events {
            viewport: Some(viewport),
            pointer: Some([500.0, 100.0]),
            ..Events::default()
        };
        assert!(events.camera_allowed());
        events.set_looking(true);
        assert!(matches!(
            events.pending.as_slice(),
            [StudioEvent::CameraCapture]
        ));
        assert_eq!(events.camera_delta(Some([495.0, 103.0])), [5.0, -3.0]);
        events.pointer = Some([1140.0, 100.0]);
        assert!(!events.camera_allowed());
        assert_eq!(events.camera_delta(Some([1139.0, 100.0])), [0.0; 2]);
        events.set_looking(false);
        events.pointer = Some([500.0, 100.0]);
        assert_eq!(events.camera_delta(Some([495.0, 103.0])), [0.0; 2]);
        events.set_looking(true);
        events.focused = false;
        assert!(!events.camera_allowed());
        events.focused = true;
        events.wants_keyboard = true;
        assert!(!events.camera_allowed());
        events.wants_keyboard = false;
        events.viewport = None;
        assert!(!events.camera_allowed());
    }

    #[test]
    fn walk_toggle_respects_viewport_focus_and_escape_exits_walk_mode() {
        let mut events = Events {
            viewport: Some(PixelRect {
                origin: [0, 20],
                size: [700, 350],
            }),
            pointer: Some([400.0, 100.0]),
            ..Events::default()
        };
        let f6 = KeyCode::F6;
        let escape = KeyCode::Escape;
        assert_eq!(
            events.walk_shortcut(f6, true, false, false),
            Some(WalkShortcut::Enter)
        );
        assert_eq!(
            events.walk_shortcut(f6, true, false, true),
            Some(WalkShortcut::Exit)
        );
        assert_eq!(events.walk_shortcut(f6, false, false, true), None);
        assert_eq!(events.walk_shortcut(f6, true, true, true), None);
        events.wants_keyboard = true;
        assert_eq!(events.walk_shortcut(f6, true, false, false), None);
        events.wants_keyboard = false;
        events.pointer = Some([800.0, 100.0]);
        assert_eq!(events.walk_shortcut(f6, true, false, false), None);
        assert_eq!(
            events.walk_shortcut(escape, true, false, true),
            Some(WalkShortcut::Exit)
        );
        assert_eq!(events.walk_shortcut(escape, true, false, false), None);
        events.focused = false;
        assert_eq!(events.walk_shortcut(escape, true, false, true), None);
    }

    #[test]
    fn fps_uses_presented_frames_over_elapsed_time() {
        let mut fps = Fps::default();
        let start = Instant::now();
        for frame in 0..60 {
            fps.presented(start + Duration::from_millis(frame * 16));
        }
        assert_eq!(fps.value, None);
        fps.presented(start + Duration::from_secs(1));
        assert_eq!(fps.value, Some(60.0));
    }
}
