use egui::{Button, Context, Event, Key, PointerButton, RawInput, TextEdit};

use crate::SceneHistory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Undo,
    Redo,
}

pub(super) fn menu(ui: &mut egui::Ui, history: &SceneHistory, enabled: bool) -> Option<Action> {
    let mut action = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button("Edit", |ui| {
            for (choice, label, shortcut, available) in [
                (Action::Undo, "Undo", "Cmd+Z", history.can_undo()),
                (Action::Redo, "Redo", "Shift+Cmd+Z", history.can_redo()),
            ] {
                if ui
                    .add_enabled(available, Button::new(label).shortcut_text(shortcut))
                    .clicked()
                {
                    action = Some(choice);
                    ui.close();
                }
            }
        });
    });
    action
}

pub(super) fn shortcut(input: &mut RawInput, context: &Context) -> Option<Action> {
    let focus = context.memory(|memory| memory.focused());
    if !input.focused
        || egui::Popup::is_any_open(context)
        || focus.is_some_and(|id| TextEdit::load_state(context, id).is_some())
        || input.events.iter().any(|event| {
            matches!(
                event,
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    ..
                } | Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                }
            )
        })
    {
        return None;
    }
    let (index, action) =
        input
            .events
            .iter()
            .enumerate()
            .find_map(|(index, event)| match event {
                Event::Key {
                    key: Key::Z,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.mac_cmd && !modifiers.alt && !modifiers.ctrl => Some((
                    index,
                    if modifiers.shift {
                        Action::Redo
                    } else {
                        Action::Undo
                    },
                )),
                _ => None,
            })?;
    input.events.remove(index);
    Some(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, shift: bool, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers {
                shift,
                mac_cmd: true,
                command: true,
                ..Default::default()
            },
        }
    }

    #[test]
    fn history_shortcuts_preserve_text_editing_and_focus_transitions() {
        let context = Context::default();
        let mut input = RawInput::default();
        input.events.push(key(Key::Z, true, false));
        assert_eq!(shortcut(&mut input, &context), Some(Action::Redo));
        assert!(input.events.is_empty());

        input.events.push(key(Key::Z, false, true));
        assert_eq!(shortcut(&mut input, &context), None);
        input.events = vec![key(Key::Tab, false, false), key(Key::Z, false, false)];
        assert_eq!(shortcut(&mut input, &context), None);
        assert_eq!(input.events.len(), 2);
        input.events.remove(0);

        let field = egui::Id::unique("editor field");
        TextEdit::store_state(&context, field, Default::default());
        context.memory_mut(|memory| memory.request_focus(field));
        assert_eq!(shortcut(&mut input, &context), None);
        assert_eq!(input.events.len(), 1);

        context.memory_mut(|memory| memory.surrender_focus(field));
        assert_eq!(shortcut(&mut input, &context), Some(Action::Undo));
        assert!(input.events.is_empty());
    }
}
