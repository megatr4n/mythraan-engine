use egui::{Align2, Color32, CursorIcon, FontId, Popup, Rect, Stroke, Ui, pos2, vec2};
use mythraan_ecs::{Entity, World};
use mythraan_math::{glam::Vec2, transform::Transform};
use mythraan_runtime::{StudioEvent, StudioKey, StudioView};

use crate::translation::{self, Axis, Drag, HANDLE_LENGTH};

#[derive(Default)]
pub(super) struct Gizmo {
    drag: Option<Drag>,
}

impl Gizmo {
    pub(super) fn cancel(&mut self, world: &mut World) {
        if let Some(drag) = self.drag.take() {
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
    ) -> bool {
        let mut claimed = self.drag.is_some();
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| !drag.matches(world, selected))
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
                        && let Some(drag) = Drag::begin(world, entity, input.view, scale, pointer)
                    {
                        self.drag = Some(drag);
                        claimed = true;
                        ui.ctx().memory_mut(|memory| {
                            if let Some(id) = memory.focused() {
                                memory.surrender_focus(id);
                            }
                        });
                    }
                }
                StudioEvent::Pointer(pixel) => {
                    if let Some(drag) = &mut self.drag {
                        drag.update(world, point(pixel));
                    }
                }
                StudioEvent::Primary(pixel, false) => {
                    if let Some(mut drag) = self.drag.take() {
                        drag.update(world, point(pixel));
                    }
                }
                StudioEvent::Key(StudioKey::Escape, true, false)
                | StudioEvent::PointerGone
                | StudioEvent::Focus(false)
                | StudioEvent::CameraCapture => self.cancel(world),
                _ => {}
            }
        }
        claimed
    }

    pub(super) fn paint(
        &self,
        ui: &Ui,
        viewport: Rect,
        view: StudioView,
        world: &World,
        selected: Option<Entity>,
    ) {
        let Some(pivot) = selected
            .filter(|&entity| world.parent(entity).is_none())
            .and_then(|entity| world.get::<Transform>(entity))
            .map(|transform| transform.translation)
        else {
            return;
        };
        let handles = translation::handles(view, pivot, ui.ctx().pixels_per_point());
        let hovered = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|&pos| {
                viewport.contains(pos) && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
            })
            .and_then(|pos| translation::hit(handles, Vec2::new(pos.x, pos.y)));
        let active = self.drag.as_ref().map(Drag::axis);
        if active.is_some() || hovered.is_some() {
            ui.ctx().set_cursor_icon(if active.is_some() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            });
        }
        let painter = ui.painter().with_clip_rect(viewport);
        for handle in handles.into_iter().flatten() {
            let (label, color) = axis_style(handle.axis);
            let origin = pos2(handle.origin.x, handle.origin.y);
            let direction = vec2(handle.direction.x, handle.direction.y);
            let highlight = active.or(hovered.map(|handle| handle.axis)) == Some(handle.axis);
            let width = if highlight { 3.0 } else { 2.0 };
            painter.arrow(origin, direction * HANDLE_LENGTH, Stroke::new(width, color));
            painter.text(
                origin + direction * (HANDLE_LENGTH + 9.0),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(12.0),
                color,
            );
        }
    }
}

fn axis_style(axis: Axis) -> (&'static str, Color32) {
    match axis {
        Axis::X => ("X", Color32::from_rgb(0xc8, 0x50, 0x4a)),
        Axis::Y => ("Y", Color32::from_rgb(0x6f, 0xa3, 0x52)),
        Axis::Z => ("Z", Color32::from_rgb(0x4a, 0x7f, 0xc1)),
    }
}
