use egui::Button;
use mythraan_ecs::Entity;
use mythraan_math::glam::Vec3;
use mythraan_scene::ScenePhysicsMass;

use super::physics_preview::preview_drag;

pub(super) fn show(
    ui: &mut egui::Ui,
    entity: Entity,
    scale: Vec3,
    current: Option<ScenePhysicsMass>,
    editing: bool,
) -> Option<Option<ScenePhysicsMass>> {
    let automatic_mass = scale.x * scale.y * scale.z;
    let mut kilograms = current.map_or(automatic_mass, ScenePhysicsMass::kilograms);
    let original = f64::from(kilograms);
    ui.push_id(("mass", entity), |ui| {
        ui.horizontal(|ui| {
            let label = ui.label("Mass (kg)");
            let field = ui
                .add_enabled(
                    editing,
                    preview_drag(&mut kilograms, 3)
                        .range(ScenePhysicsMass::MIN_KG..=ScenePhysicsMass::MAX_KG)
                        .clamp_existing_to_range(false)
                        .custom_formatter(|value, _| format!("{value:.3}"))
                        .custom_parser(|text| {
                            let text = text.trim();
                            // Focusing the field and leaving its rounded display unchanged keeps
                            // the full-precision value and the current Auto state.
                            if text == format!("{original:.3}") {
                                return ScenePhysicsMass::new(original as f32).map(|_| original);
                            }
                            let mass = ScenePhysicsMass::new(text.parse::<f32>().ok()?)?;
                            Some(f64::from(mass.kilograms()))
                        }),
                )
                .labelled_by(label.id);
            let explicit = ScenePhysicsMass::new(automatic_mass);
            let auto = ui
                .add_enabled(
                    editing && (current.is_some() || explicit.is_some()),
                    Button::selectable(current.is_none(), "Auto"),
                )
                .on_hover_text(if current.is_some() {
                    "Calculate mass from the prop's scale"
                } else {
                    "Keep this mass when the prop's scale changes"
                });
            if auto.clicked() {
                if current.is_some() {
                    Some(None)
                } else {
                    explicit.map(Some)
                }
            } else if editing && field.changed() {
                ScenePhysicsMass::new(kilograms)
                    .filter(|mass| current != Some(*mass))
                    .map(Some)
            } else {
                None
            }
        })
        .inner
    })
    .inner
}
