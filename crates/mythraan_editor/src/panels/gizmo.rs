use egui::{Align2, Color32, CursorIcon, FontId, Popup, Rect, Stroke, Ui, pos2, vec2};
use mythraan_ecs::{Entity, World};
use mythraan_math::{glam::Vec2, transform::Transform};
use mythraan_runtime::{StudioEvent, StudioKey, StudioView};

use crate::{
    rotation, scaling,
    translation::{self, Axis, HANDLE_LENGTH},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Move,
    Rotate,
    Scale,
}

enum Drag {
    Move(translation::Drag),
    Rotate(rotation::Drag),
    Scale(scaling::Drag),
}

impl Drag {
    fn axis(&self) -> Axis {
        match self {
            Self::Move(drag) => drag.axis(),
            Self::Rotate(drag) => drag.axis(),
            Self::Scale(drag) => drag.axis(),
        }
    }

    fn matches(&self, world: &World, selected: Option<Entity>) -> bool {
        match self {
            Self::Move(drag) => drag.matches(world, selected),
            Self::Rotate(drag) => drag.matches(world, selected),
            Self::Scale(drag) => drag.matches(world, selected),
        }
    }

    fn update(&mut self, world: &mut World, point: Vec2) {
        match self {
            Self::Move(drag) => drag.update(world, point),
            Self::Rotate(drag) => drag.update(world, point),
            Self::Scale(drag) => drag.update(world, point),
        }
    }

    fn cancel(self, world: &mut World) {
        match self {
            Self::Move(drag) => drag.cancel(world),
            Self::Rotate(drag) => drag.cancel(world),
            Self::Scale(drag) => drag.cancel(world),
        }
    }
}

#[derive(Default)]
pub(super) struct Gizmo {
    mode: Mode,
    drag: Option<(Drag, Transform)>,
}

impl Gizmo {
    pub(super) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn tools(&mut self, ui: &mut Ui, world: &mut World) {
        let before = self.mode;
        ui.selectable_value(&mut self.mode, Mode::Move, "Move");
        ui.selectable_value(&mut self.mode, Mode::Rotate, "Rotate");
        ui.selectable_value(&mut self.mode, Mode::Scale, "Scale");
        if self.mode != before {
            self.cancel(world);
        }
    }

    pub(super) fn cancel(&mut self, world: &mut World) {
        if let Some((drag, _)) = self.drag.take() {
            drag.cancel(world);
        }
    }

    pub(super) fn update(
        &mut self,
        ui: &Ui,
        world: &mut World,
        selected: Option<Entity>,
        input: super::ViewportInput<'_>,
        rect: Rect,
    ) -> (bool, bool) {
        let mut claimed = self.drag.is_some();
        let mut committed = false;
        if self
            .drag
            .as_ref()
            .is_some_and(|(drag, _)| !drag.matches(world, selected))
        {
            self.drag = None;
        }
        let scale = ui.ctx().pixels_per_point();
        let point = |pixel| Vec2::from_array(pixel) / scale;
        for event in input.events {
            match *event {
                StudioEvent::Primary(pixel, true) if self.drag.is_none() => {
                    let pointer = point(pixel);
                    let pos = pos2(pointer.x, pointer.y);
                    if rect.contains(pos)
                        && !Popup::is_any_open(ui.ctx())
                        && ui
                            .ctx()
                            .layer_id_at(pos)
                            .is_none_or(|layer| layer == ui.layer_id())
                        && let Some(entity) = selected
                        && let Some(&before) = world.get::<Transform>(entity)
                        && let Some(drag) = match self.mode {
                            Mode::Move => {
                                translation::Drag::begin(world, entity, input.view, scale, pointer)
                                    .map(Drag::Move)
                            }
                            Mode::Rotate => {
                                rotation::Drag::begin(world, entity, input.view, scale, pointer)
                                    .map(Drag::Rotate)
                            }
                            Mode::Scale => {
                                scaling::Drag::begin(world, entity, input.view, scale, pointer)
                                    .map(Drag::Scale)
                            }
                        }
                    {
                        self.drag = Some((drag, before));
                        claimed = true;
                        ui.ctx().memory_mut(|memory| {
                            if let Some(id) = memory.focused() {
                                memory.surrender_focus(id);
                            }
                        });
                    }
                }
                StudioEvent::Pointer(pixel) => {
                    if let Some((drag, _)) = &mut self.drag {
                        drag.update(world, point(pixel));
                    }
                }
                StudioEvent::Primary(pixel, false) => {
                    if let Some((mut drag, before)) = self.drag.take() {
                        drag.update(world, point(pixel));
                        committed |= selected
                            .and_then(|entity| world.get::<Transform>(entity))
                            .is_some_and(|after| *after != before);
                    }
                }
                StudioEvent::Key(StudioKey::Escape, true, false)
                | StudioEvent::PointerGone
                | StudioEvent::Focus(false)
                | StudioEvent::CameraCapture => self.cancel(world),
                _ => {}
            }
        }
        (claimed, committed)
    }

    pub(super) fn paint(
        &self,
        ui: &Ui,
        viewport: Rect,
        view: StudioView,
        world: &World,
        selected: Option<Entity>,
    ) {
        let Some(&transform) = selected
            .filter(|&entity| world.parent(entity).is_none())
            .and_then(|entity| world.get::<Transform>(entity))
        else {
            return;
        };
        let scale = ui.ctx().pixels_per_point();
        let pointer = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|&pos| {
                viewport.contains(pos) && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
            })
            .map(|pos| Vec2::new(pos.x, pos.y));
        let active = self.drag.as_ref().map(|(drag, _)| drag.axis());
        let painter = ui.painter().with_clip_rect(viewport);
        let hovered = match self.mode {
            Mode::Move => paint_axes(
                &painter,
                translation::handles(view, transform.translation, scale),
                pointer,
                active,
                Mode::Move,
            ),
            Mode::Rotate => paint_rotation(
                &painter,
                rotation::rings(view, transform.translation, scale),
                pointer,
                active,
            ),
            Mode::Scale => paint_axes(
                &painter,
                scaling::handles(view, transform, scale),
                pointer,
                active,
                Mode::Scale,
            ),
        };
        if hovered || active.is_some() {
            ui.ctx().set_cursor_icon(if active.is_some() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            });
        }
    }
}

fn paint_axes(
    painter: &egui::Painter,
    handles: [Option<translation::Handle>; 3],
    pointer: Option<Vec2>,
    active: Option<Axis>,
    mode: Mode,
) -> bool {
    let square_tips = mode == Mode::Scale;
    let hovered = pointer.and_then(|pos| {
        if square_tips {
            scaling::hit(handles, pos)
        } else {
            translation::hit(handles, pos)
        }
    });
    for handle in handles.into_iter().flatten() {
        let (label, color) = axis_style(handle.axis);
        let origin = pos2(handle.origin.x, handle.origin.y);
        let direction = vec2(handle.direction.x, handle.direction.y);
        let highlight = active.or(hovered.map(|handle| handle.axis)) == Some(handle.axis);
        let width = if highlight { 3.0 } else { 2.0 };
        let stroke = Stroke::new(width, color);
        if square_tips {
            let tip = scaling::tip(handle);
            let tip = pos2(tip.x, tip.y);
            painter.line_segment([origin, tip], stroke);
            painter.rect_filled(
                Rect::from_center_size(tip, egui::Vec2::splat(scaling::TIP_SIZE)),
                1,
                color,
            );
        } else {
            painter.arrow(origin, direction * HANDLE_LENGTH, stroke);
        }
        painter.text(
            origin + direction * (HANDLE_LENGTH + 9.0),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(12.0),
            color,
        );
    }
    hovered.is_some()
}

fn paint_rotation(
    painter: &egui::Painter,
    rings: [Option<rotation::Ring>; 3],
    pointer: Option<Vec2>,
    active: Option<Axis>,
) -> bool {
    let hovered = pointer.and_then(|pos| rotation::hit(rings, pos));
    let highlight = active.or(hovered.map(|ring| ring.axis));
    for ring in rings.into_iter().flatten() {
        let (_, color) = axis_style(ring.axis);
        let width = if highlight == Some(ring.axis) {
            3.0
        } else {
            2.0
        };
        let points = ring
            .points()
            .into_iter()
            .map(|point| pos2(point.x, point.y))
            .collect();
        painter.add(egui::Shape::line(points, Stroke::new(width, color)));
    }
    hovered.is_some()
}

fn axis_style(axis: Axis) -> (&'static str, Color32) {
    match axis {
        Axis::X => ("X", Color32::from_rgb(0xc8, 0x50, 0x4a)),
        Axis::Y => ("Y", Color32::from_rgb(0x6f, 0xa3, 0x52)),
        Axis::Z => ("Z", Color32::from_rgb(0x4a, 0x7f, 0xc1)),
    }
}
