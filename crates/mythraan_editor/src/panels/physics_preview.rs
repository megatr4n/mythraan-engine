use egui::{DragValue, RichText};
use mythraan_ecs::Entity;
use mythraan_scene::ScenePhysicsSurface;

pub(super) fn show(
    ui: &mut egui::Ui,
    entity: Entity,
    current: ScenePhysicsSurface,
    editing: bool,
) -> Option<ScenePhysicsSurface> {
    ui.separator();
    ui.label(RichText::new("Physics Preview").small().strong());
    let restitution = show_coefficient(
        ui,
        ("restitution", entity),
        "Restitution",
        current.restitution(),
        editing,
    );
    let friction = show_coefficient(
        ui,
        ("friction", entity),
        "Friction",
        current.friction(),
        editing,
    );
    ScenePhysicsSurface::new(
        friction.unwrap_or(current.friction()),
        restitution.unwrap_or(current.restitution()),
    )
    .filter(|surface| *surface != current)
}

fn show_coefficient(
    ui: &mut egui::Ui,
    id: (&str, Entity),
    label: &str,
    mut coefficient: f32,
    editing: bool,
) -> Option<f32> {
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            let label = ui.label(label);
            let response = ui
                .add_enabled(
                    editing,
                    preview_drag(&mut coefficient, 2)
                        .range(0.0..=1.0)
                        .custom_parser(|text| {
                            text.trim()
                                .parse::<f64>()
                                .ok()
                                .filter(|value| (0.0..=1.0).contains(value))
                        }),
                )
                .labelled_by(label.id);
            (editing && response.changed()).then_some(coefficient)
        })
        .inner
    })
    .inner
}

pub(super) fn preview_drag(value: &mut f32, decimals: usize) -> DragValue<'_> {
    DragValue::new(value)
        .speed(0.01)
        .fixed_decimals(decimals)
        .update_while_editing(false)
}
