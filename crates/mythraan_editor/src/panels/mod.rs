use egui::{
    Align, Color32, FontData, FontDefinitions, FontFamily, Frame, Layout, Panel, Rect, RichText,
    ScrollArea,
};
use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_reflect::{RegisterTypeError, TypeRegistry};

use crate::TransformEdit;

mod inspector;

const CHROME: Color32 = Color32::from_rgb(25, 28, 33);
const PANEL: Color32 = Color32::from_rgb(31, 35, 40);
const TEXT: Color32 = Color32::from_rgb(228, 233, 239);
const MUTED: Color32 = Color32::from_rgb(150, 163, 178);

/// The result of displaying the editor panels for one frame.
pub(crate) struct PanelFrame {
    /// egui output for the editor's own window and painting integration.
    pub output: egui::FullOutput,
    /// Visible area of the 3D scene in points.
    pub viewport: Rect,
    /// Whether the grid control was clicked.
    pub toggle_grid: bool,
}

/// Scene panels, object selection, and transform inspector.
pub(crate) struct EditorPanels {
    context: egui::Context,
    registry: TypeRegistry,
    selected: Option<Entity>,
}

impl EditorPanels {
    /// Initializes the original theme and registers the reflected transform fields.
    pub fn new() -> Result<Self, RegisterTypeError> {
        let mut registry = TypeRegistry::new();
        inspector::register(&mut registry)?;
        Ok(Self {
            context: themed_context(),
            registry,
            selected: None,
        })
    }

    pub(crate) fn reset_context(&mut self) {
        self.context = themed_context();
    }

    /// Borrows the retained context for tessellation and focus queries.
    pub const fn context(&self) -> &egui::Context {
        &self.context
    }

    /// Shows panels and applies any validated edit before the caller collects the scene.
    pub fn show(
        &mut self,
        input: egui::RawInput,
        world: &mut World,
        objects: &[(Entity, &'static str)],
        fps: Option<f64>,
    ) -> PanelFrame {
        self.selected = self.selected.filter(|entity| {
            world.get::<Transform>(*entity).is_some()
                && objects.iter().any(|(object, _)| object == entity)
        });
        let mut viewport = Rect::NOTHING;
        let mut toggle_grid = false;
        let mut pending = None;
        let frame = |color| Frame::new().fill(color).inner_margin(10);
        let output = self.context.run_ui(input, |ui| {
            Panel::top("toolbar").frame(frame(CHROME)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Studio").size(17.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        toggle_grid |= ui
                            .button("Grid  G")
                            .on_hover_text("Toggle viewport grid")
                            .clicked();
                    });
                });
            });
            Panel::bottom("status").frame(frame(CHROME)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} objects", objects.len())).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let fps =
                            fps.map_or_else(|| "FPS …".to_owned(), |fps| format!("{fps:.0} FPS"));
                        ui.label(RichText::new(fps).color(MUTED));
                    });
                });
            });
            let width = ui.available_width();
            Panel::left("objects")
                .exact_size((width * 0.20).clamp(126.0, 192.0))
                .resizable(false)
                .frame(frame(PANEL))
                .show(ui, |ui| {
                    ui.label(RichText::new("Objects").strong());
                    ui.add_space(7.0);
                    ScrollArea::vertical().show(ui, |ui| {
                        for &(entity, label) in objects {
                            if ui
                                .push_id(entity, |ui| {
                                    ui.selectable_label(self.selected == Some(entity), label)
                                })
                                .inner
                                .clicked()
                            {
                                self.selected = Some(entity);
                            }
                        }
                    });
                });
            Panel::right("inspector")
                .exact_size((width * 0.24).clamp(155.0, 230.0))
                .resizable(false)
                .frame(frame(PANEL))
                .show(ui, |ui| {
                    ui.label(RichText::new("Inspector").strong());
                    let Some(entity) = self.selected else {
                        ui.add_space(7.0);
                        ui.label(RichText::new("Select an object").color(MUTED));
                        return;
                    };
                    if let Some((_, name)) = objects.iter().find(|(object, _)| *object == entity) {
                        ui.label(RichText::new(*name).color(MUTED));
                    }
                    if let Some(&transform) = world.get::<Transform>(entity) {
                        ScrollArea::vertical().show(ui, |ui| {
                            if let Some(after) = ui
                                .push_id(entity, |ui| {
                                    inspector::show(ui, &self.registry, transform)
                                })
                                .inner
                            {
                                pending = TransformEdit::new(world, entity, after);
                            }
                        });
                    }
                });
            viewport = ui.available_rect_before_wrap();
        });
        if let Some(edit) = pending {
            edit.apply(world);
        }
        PanelFrame {
            output,
            viewport,
            toggle_grid,
        }
    }
}

fn themed_context() -> egui::Context {
    let context = egui::Context::default();
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "Roboto".into(),
        std::sync::Arc::new(FontData::from_static(include_bytes!(
            "../../assets/Roboto-Regular.ttf"
        ))),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("Roboto".into());
    }
    context.set_fonts(fonts);
    context.set_theme(egui::Theme::Dark);
    context.style_mut_of(egui::Theme::Dark, |style| {
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.selection.bg_fill = Color32::from_rgb(56, 81, 104);
        style.visuals.selection.stroke.color = Color32::from_rgb(132, 193, 232);
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(43, 49, 57);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 64, 76);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(56, 81, 104);
    });
    context.options_mut(|options| options.zoom_with_keyboard = false);
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_leave_a_viewport_and_clear_stale_selection() {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        let mut editor = EditorPanels::new().unwrap();
        editor.selected = Some(entity);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 540.0),
            )),
            ..Default::default()
        };
        let frame = editor.show(input.clone(), &mut world, &[(entity, "Block")], Some(60.0));
        assert!(frame.viewport.width() > 520.0 && frame.viewport.height() > 400.0);
        assert!(!frame.output.shapes.is_empty());
        frame.output.drop_without_applying_deltas();
        assert!(world.despawn(entity));
        editor
            .show(input, &mut world, &[], None)
            .output
            .drop_without_applying_deltas();
        assert_eq!(editor.selected, None);
    }

    #[test]
    fn object_list_click_and_inspector_drag_edit_only_the_selected_transform() {
        let mut world = World::new();
        let left = world.spawn().unwrap();
        let right = world.spawn().unwrap();
        for entity in [left, right] {
            world.insert(entity, Transform::IDENTITY).unwrap();
        }
        let mut editor = EditorPanels::new().unwrap();
        let objects = [(left, "Platform"), (right, "Pillar")];
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 540.0),
            )),
            events,
            ..Default::default()
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        fn find_text(
            shapes: &[egui::epaint::ClippedShape],
            matches: impl Fn(&str, egui::Pos2) -> bool,
        ) -> Option<egui::Pos2> {
            fn visit(
                shape: &egui::Shape,
                matches: &impl Fn(&str, egui::Pos2) -> bool,
            ) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(text) if matches(text.galley.text(), text.pos) => {
                        Some(text.pos + text.galley.rect.center().to_vec2())
                    }
                    egui::Shape::Vec(shapes) => {
                        shapes.iter().find_map(|shape| visit(shape, matches))
                    }
                    _ => None,
                }
            }
            shapes
                .iter()
                .find_map(|shape| visit(&shape.shape, &matches))
        }
        let initial = editor.show(input(vec![]), &mut world, &objects, None);
        let row = find_text(&initial.output.shapes, |text, _| text == "Pillar");
        initial.output.drop_without_applying_deltas();
        let row = row.unwrap();
        editor
            .show(
                input(vec![egui::Event::PointerMoved(row), button(row, true)]),
                &mut world,
                &objects,
                None,
            )
            .output
            .drop_without_applying_deltas();
        let selected = editor.show(input(vec![button(row, false)]), &mut world, &objects, None);
        let x_number = find_text(&selected.output.shapes, |text, pos| {
            pos.x > 750.0 && text.parse::<f32>() == Ok(0.0)
        });
        selected.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(right));
        let x_number = x_number.unwrap();
        let destination = x_number + egui::vec2(48.0, 0.0);
        for events in [
            vec![egui::Event::PointerMoved(x_number)],
            vec![button(x_number, true)],
            vec![egui::Event::PointerMoved(destination)],
            vec![button(destination, false)],
        ] {
            editor
                .show(input(events), &mut world, &objects, None)
                .output
                .drop_without_applying_deltas();
        }
        assert_eq!(world.get::<Transform>(left), Some(&Transform::IDENTITY));
        let changed = world.get::<Transform>(right).unwrap();
        assert!(changed.translation.x > 0.0);
        assert_eq!(changed.translation.y, 0.0);
        assert_eq!(changed.translation.z, 0.0);
        assert_eq!(changed.rotation, Transform::IDENTITY.rotation);
        assert_eq!(changed.scale, Transform::IDENTITY.scale);
    }
}
