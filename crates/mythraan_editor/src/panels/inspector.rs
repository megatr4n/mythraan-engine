use egui::{Align, Color32, DragValue, Layout, Rect, RichText, pos2, vec2};
use mythraan_math::{
    glam::{EulerRot, Quat, Vec3},
    transform::Transform,
};
use mythraan_reflect::{Reflect, ReflectFields, TypeRegistry};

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

pub(super) fn show(
    ui: &mut egui::Ui,
    registry: &TypeRegistry,
    original: Transform,
) -> Option<Transform> {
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
    let mut changed = false;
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
                    changed |= response.changed();
                    rotated |= response.changed() && name == "rotation";
                }
            });
        });
    }
    let [x, y, z] = fields.rotation.map(f32::to_radians);
    changed.then(|| Transform {
        translation: Vec3::from_array(fields.position),
        rotation: if rotated && [x, y, z].iter().all(|v| v.is_finite()) {
            Quat::from_euler(EulerRot::XYZ, x, y, z)
        } else if rotated {
            Quat::NAN
        } else {
            original.rotation
        },
        scale: Vec3::from_array(fields.scale),
    })
}
