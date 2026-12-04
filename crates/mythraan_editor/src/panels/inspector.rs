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
    let angles = original.rotation.to_euler(EulerRot::XYZ);
    let mut fields = Fields {
        position: original.translation.to_array(),
        rotation: [
            angles.0.to_degrees(),
            angles.1.to_degrees(),
            angles.2.to_degrees(),
        ],
        scale: original.scale.to_array(),
    };
    let info = registry.get_by_id(std::any::TypeId::of::<Fields>())?;
    let mut changed = false;
    let mut rotated = false;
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
        ui.add_space(9.0);
        ui.label(label);
        ui.push_id(name, |ui| {
            for (axis, value) in ["X", "Y", "Z"].into_iter().zip(values) {
                let edited = ui
                    .horizontal(|ui| {
                        ui.add_sized([16.0, 21.0], egui::Label::new(axis));
                        let mut input = egui::DragValue::new(value)
                            .speed(speed)
                            .max_decimals(3)
                            .update_while_editing(false);
                        if name == "scale" {
                            input = input.range(0.001..=1000.0);
                        }
                        ui.add_sized([ui.available_width(), 21.0], input).changed()
                    })
                    .inner;
                changed |= edited;
                rotated |= edited && name == "rotation";
            }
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
