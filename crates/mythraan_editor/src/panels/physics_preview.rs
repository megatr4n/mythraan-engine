use egui::{DragValue, RichText};
use mythraan_ecs::Entity;
use mythraan_runtime::StudioCapsuleSize;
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

pub(super) fn capsule_dimensions(
    ui: &mut egui::Ui,
    entity: Entity,
    current: StudioCapsuleSize,
    editing: bool,
    error: Option<&str>,
) -> Option<Result<StudioCapsuleSize, &'static str>> {
    ui.label(RichText::new("Capsule · preview only").small().strong());
    let mut radius = current.radius();
    let mut height = current.height();
    let changed =
        [("Radius · m", &mut radius), ("Height · m", &mut height)].map(|(name, value)| {
            ui.push_id((name, entity), |ui| {
                ui.horizontal(|ui| {
                    let label = ui.label(name);
                    ui.add_enabled(editing, preview_drag(value, 2))
                        .labelled_by(label.id)
                        .changed()
                })
                .inner
            })
            .inner
        });
    if let Some(error) = error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    (editing && changed.contains(&true)).then(|| {
        StudioCapsuleSize::new(radius, height).ok_or(
            "Radius must be 0.05–2.00 m. Height must be 0.02 m more than twice the radius, up to 6.00 m.",
        )
    })
}
