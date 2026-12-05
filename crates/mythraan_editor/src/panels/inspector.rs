use egui::{Align, Color32, DragValue, Layout, Rect, RichText, pos2, vec2};
use mythraan_ecs::{Entity, World};
use mythraan_math::{
    glam::{EulerRot, Quat, Vec3},
    transform::Transform,
};
use mythraan_reflect::{Reflect, ReflectFields, TypeRegistry};

use crate::{
    SceneHistory, TransformEdit,
    commands::{DragTransform, record_transform},
};

/// Reflected editor view of the math crate's transform. Rotation is intrinsic XYZ in degrees.
#[derive(Reflect)]
struct Fields {
    position: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
}

pub(super) fn register(
    registry: &mut TypeRegistry,
) -> Result<(), mythraan_reflect::RegisterTypeError> {
    registry.register::<Fields>()
}

pub(super) struct InspectorFrame {
    active: Option<egui::Id>,
    change: Option<(egui::Id, Transform)>,
}

pub(super) struct Draft {
    field: egui::Id,
    drag: DragTransform,
}

pub(super) fn finish(
    draft: &mut Option<Draft>,
    world: &mut World,
    history: &mut SceneHistory,
    cancel: bool,
) {
    if let Some(Draft { drag, .. }) = draft.take() {
        if cancel {
            drag.cancel(world);
        } else if drag.matches(world, Some(drag.entity)) {
            record_transform(history, world, drag.entity, drag.start);
        }
    }
}

pub(super) fn update(
    draft: &mut Option<Draft>,
    world: &mut World,
    history: &mut SceneHistory,
    frame: Option<(Entity, InspectorFrame)>,
) {
    let Some((entity, frame)) = frame else {
        finish(draft, world, history, false);
        return;
    };
    if draft.as_ref().is_some_and(|draft| {
        !draft.drag.matches(world, Some(entity))
            || frame.change.is_some_and(|(field, _)| field != draft.field)
    }) {
        finish(draft, world, history, false);
    }
    if let Some((field, value)) = frame.change
        && let Some(edit) = TransformEdit::new(world, entity, value)
    {
        if draft.is_none() {
            *draft = DragTransform::begin(world, entity).map(|drag| Draft { field, drag });
        }
        if let Some(draft) = draft {
            draft.drag.apply(world, edit.after);
        }
    }
    if draft
        .as_ref()
        .is_some_and(|draft| frame.active != Some(draft.field))
    {
        finish(draft, world, history, false);
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    registry: &TypeRegistry,
    original: Transform,
) -> Option<InspectorFrame> {
    let (x, y, z) = original.rotation.to_euler(EulerRot::XYZ);
    let mut fields = Fields {
        position: original.translation.to_array(),
        rotation: [x, y, z].map(|angle| {
            if angle == 0.0 {
                0.0
            } else {
                angle.to_degrees()
            }
        }),
        scale: original.scale.to_array(),
    };
    let info = registry.get_by_id(std::any::TypeId::of::<Fields>())?;
    let mut active = None;
    let mut changed = None;
    let mut rotated = false;
    let inline_labels = ui.available_width() >= 280.0;
    let label_width = 76.0;
    for field in info.fields().iter().filter(|field| !field.is_hidden()) {
        let name = field.name();
        let Some(values) = fields
            .field_mut(name)
            .and_then(|field| field.downcast_mut::<[f32; 3]>())
        else {
            continue;
        };
        let (label, speed) = match name {
            "position" => ("Position · m", 0.025),
            "rotation" => ("Rotation · °", 0.5),
            "scale" => ("Scale", 0.01),
            _ => continue,
        };
        if !inline_labels {
            ui.label(RichText::new(label).small().color(super::MUTED));
        }
        ui.push_id(name, |ui| {
            ui.horizontal(|ui| {
                if inline_labels {
                    ui.allocate_ui_with_layout(
                        vec2(label_width, 24.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(label_width);
                            ui.label(RichText::new(label).small().color(super::MUTED));
                        },
                    );
                }
                let width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
                let axes = [
                    ("X  ", Color32::from_rgb(0xc8, 0x50, 0x4a)),
                    ("Y  ", Color32::from_rgb(0x6f, 0xa3, 0x52)),
                    ("Z  ", Color32::from_rgb(0x4a, 0x7f, 0xc1)),
                ];
                for ((axis, color), value) in axes.into_iter().zip(values) {
                    let mut input = DragValue::new(value)
                        .prefix(RichText::new(axis).small())
                        .speed(speed)
                        .fixed_decimals(3)
                        .update_while_editing(true);
                    if name == "scale" {
                        input = input.range(crate::scaling::MIN_SCALE..=crate::scaling::MAX_SCALE);
                    }
                    let response = ui
                        .scope(|ui| {
                            ui.visuals_mut().widgets.inactive.bg_fill = super::FIELD;
                            ui.visuals_mut().widgets.inactive.weak_bg_fill = super::FIELD;
                            ui.add_sized([width, 24.0], input)
                        })
                        .inner;
                    let field = response.rect;
                    ui.painter().rect_filled(
                        Rect::from_min_max(
                            pos2(field.left() + 2.0, field.top() + 4.0),
                            pos2(field.left() + 4.0, field.bottom() - 4.0),
                        ),
                        1,
                        color,
                    );
                    if response.has_focus() || response.dragged() {
                        active = Some(response.id);
                    }
                    if response.changed() {
                        changed = Some(response.id);
                        rotated |= name == "rotation";
                    }
                }
            });
        });
    }
    let [x, y, z] = fields.rotation.map(f32::to_radians);
    Some(InspectorFrame {
        active,
        change: changed.map(|field| {
            (
                field,
                Transform {
                    translation: Vec3::from_array(fields.position),
                    rotation: if rotated && [x, y, z].iter().all(|v| v.is_finite()) {
                        Quat::from_euler(EulerRot::XYZ, x, y, z)
                    } else if rotated {
                        Quat::NAN
                    } else {
                        original.rotation
                    },
                    scale: Vec3::from_array(fields.scale),
                },
            )
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_runtime::{
        STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
    };
    use mythraan_scene::{SceneDocument, SceneObject};

    #[test]
    fn live_history_groups_inspector_previews_and_discards_cancelled_values() {
        let before = Transform::IDENTITY;
        let document = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Cube".to_owned(),
                transform: before.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _resources) = studio_world_from_document(&document).unwrap();
        let entity = world.query::<&Transform>().next().unwrap().0;
        let field = egui::Id::unique("position");
        let frame = |x| {
            Some((
                entity,
                InspectorFrame {
                    active: Some(field),
                    change: Some((
                        field,
                        Transform {
                            translation: Vec3::X * x,
                            ..before
                        },
                    )),
                },
            ))
        };
        let mut draft = None;
        let mut history = SceneHistory::default();
        update(&mut draft, &mut world, &mut history, frame(1.0));
        update(&mut draft, &mut world, &mut history, frame(2.0));
        assert_eq!(world.get::<Transform>(entity).unwrap().translation.x, 2.0);
        assert!(!history.can_undo());
        finish(&mut draft, &mut world, &mut history, true);
        assert_eq!(world.get::<Transform>(entity), Some(&before));
        assert!(!history.can_undo());

        update(&mut draft, &mut world, &mut history, frame(3.0));
        update(&mut draft, &mut world, &mut history, frame(4.0));
        update(
            &mut draft,
            &mut world,
            &mut history,
            Some((
                entity,
                InspectorFrame {
                    active: None,
                    change: None,
                },
            )),
        );
        assert!(history.undo(&mut world).unwrap());
        assert_eq!(world.get::<Transform>(entity), Some(&before));
        assert!(!history.can_undo());
        assert!(history.redo(&mut world).unwrap());
        assert_eq!(world.get::<Transform>(entity).unwrap().translation.x, 4.0);
    }
}
