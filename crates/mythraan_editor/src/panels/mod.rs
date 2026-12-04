use egui::{
    Align, Align2, Button, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout,
    Margin, Panel, Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, WidgetInfo, pos2,
    vec2,
};
use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_reflect::{RegisterTypeError, TypeRegistry};

use crate::TransformEdit;

mod inspector;

const CHROME: Color32 = Color32::from_rgb(24, 26, 28);
const PANEL: Color32 = Color32::from_rgb(31, 34, 36);
const BORDER: Color32 = Color32::from_rgb(55, 59, 61);
const TEXT: Color32 = Color32::from_rgb(224, 227, 226);
const MUTED: Color32 = Color32::from_rgb(155, 163, 162);
const ACCENT: Color32 = Color32::from_rgb(116, 187, 169);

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
    select_on_open: bool,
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
            select_on_open: true,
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
        let editable = |entity| world.get::<Transform>(entity).is_some();
        self.selected = self.selected.filter(|&entity| {
            editable(entity) && objects.iter().any(|(object, _)| *object == entity)
        });
        if std::mem::take(&mut self.select_on_open) && self.selected.is_none() {
            self.selected = objects
                .iter()
                .map(|(entity, _)| *entity)
                .find(|&id| editable(id));
        }
        let mut viewport = Rect::NOTHING;
        let mut toggle_grid = false;
        let mut pending = None;
        let chrome = |height| {
            Frame::new()
                .fill(CHROME)
                .inner_margin(Margin::symmetric(10, height))
        };
        let panel = Frame::new().fill(PANEL).inner_margin(9);
        let output = self.context.run_ui(input, |ui| {
            Panel::top("toolbar").frame(chrome(5)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Studio").size(14.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        toggle_grid |= ui
                            .add(Button::new(("Grid", RichText::new("G").color(MUTED))).small())
                            .on_hover_text("Toggle the viewport grid")
                            .clicked();
                    });
                });
            });
            Panel::bottom("status").frame(chrome(3)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Click viewport to look   ·   Esc to release")
                            .small()
                            .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let fps =
                            fps.map_or_else(|| "FPS …".to_owned(), |fps| format!("{fps:.0} FPS"));
                        ui.label(RichText::new(fps).small().color(MUTED));
                    });
                });
            });
            let width = ui.available_width();
            Panel::left("objects")
                .exact_size((width * 0.18).clamp(120.0, 176.0))
                .resizable(false)
                .frame(panel)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Objects").strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(objects.len().to_string())
                                    .small()
                                    .color(MUTED),
                            );
                        });
                    });
                    ui.separator();
                    ScrollArea::vertical().show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for &(entity, label) in objects {
                            let selected = self.selected == Some(entity);
                            let row = ui
                                .push_id(entity, |ui| object_row(ui, label, selected))
                                .inner;
                            if row.clicked() {
                                self.selected = Some(entity);
                            }
                        }
                    });
                });
            Panel::right("inspector")
                .exact_size((width * 0.255).clamp(190.0, 248.0))
                .resizable(false)
                .frame(panel)
                .show(ui, |ui| {
                    ui.label(RichText::new("Inspector").strong());
                    ui.separator();
                    let Some(entity) = self.selected else {
                        ui.label(
                            RichText::new("Select an object to edit its transform.")
                                .small()
                                .color(MUTED),
                        );
                        return;
                    };
                    if let Some((_, name)) = objects.iter().find(|(object, _)| *object == entity) {
                        ui.label(RichText::new(*name).size(15.0).strong());
                    }
                    if let Some(&transform) = world.get::<Transform>(entity) {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Local transform").small().color(MUTED));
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

fn object_row(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::click());
    row.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), selected, label));
    let painter = ui.painter().with_clip_rect(rect);
    if selected {
        painter.rect_filled(rect, 2, ui.visuals().selection.bg_fill);
        let marker = Rect::from_min_max(
            pos2(rect.left() + 1.0, rect.top() + 4.0),
            pos2(rect.left() + 3.0, rect.bottom() - 4.0),
        );
        painter.rect_filled(marker, 1, ACCENT);
    } else if row.hovered() {
        painter.rect_filled(rect, 2, ui.visuals().widgets.hovered.bg_fill);
    }
    if row.has_focus() {
        painter.rect_stroke(rect, 2, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
    }
    painter.text(
        rect.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        TEXT,
    );
    row.on_hover_cursor(egui::CursorIcon::PointingHand)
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
        style.spacing.item_spacing = vec2(5.0, 4.0);
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.extreme_bg_color = CHROME;
        style.visuals.widgets.noninteractive.bg_stroke.color = BORDER;
        style.visuals.selection.bg_fill = Color32::from_rgb(41, 65, 61);
        style.visuals.selection.stroke.color = ACCENT;
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(40, 44, 46);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 56, 57);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(46, 71, 65);
        style.visuals.widgets.active.bg_stroke.color = ACCENT;
        for widget in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            widget.corner_radius = 2.into();
        }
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
        assert_eq!(editor.selected, Some(entity));
        let small = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 360.0),
            )),
            ..Default::default()
        };
        let frame = editor.show(small, &mut world, &[(entity, "Block")], Some(60.0));
        assert!(frame.viewport.width() > 300.0 && frame.viewport.height() > 280.0);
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
        assert!(
            row.y < 135.0,
            "object rows must stay below the panel header"
        );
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
