use std::collections::HashMap;

use egui::Button;
use mythraan_ecs::{Entity, World};
use mythraan_math::glam::Vec3;
use mythraan_runtime::{PreviewMass, StudioTarget};

use super::physics_preview::preview_drag;

#[derive(Default)]
pub(super) struct Overrides {
    values: HashMap<Entity, (StudioTarget, PreviewMass)>,
}

impl Overrides {
    pub(super) fn get(&self, world: &World, entity: Entity) -> Option<PreviewMass> {
        let (target, mass) = self.values.get(&entity)?;
        (target.resolve(world) == Some(entity)).then_some(*mass)
    }

    pub(super) fn set(&mut self, world: &World, entity: Entity, mass: Option<PreviewMass>) {
        if let Some(mass) = mass {
            if let Some(target) = StudioTarget::capture(world, entity) {
                self.values.insert(entity, (target, mass));
            }
        } else {
            self.values.remove(&entity);
        }
    }

    pub(super) fn prune(&mut self, world: &World) {
        self.values.retain(|entity, _| world.is_alive(*entity));
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    entity: Entity,
    scale: Vec3,
    current: Option<PreviewMass>,
    editing: bool,
) -> Option<Option<PreviewMass>> {
    let mut kilograms = current.map_or(scale.x * scale.y * scale.z, PreviewMass::kilograms);
    ui.push_id(("mass", entity), |ui| {
        ui.horizontal(|ui| {
            let label = ui.label("Mass (kg)");
            let field = ui
                .add_enabled(
                    editing,
                    preview_drag(&mut kilograms, 3)
                        .range(PreviewMass::MIN_KG..=PreviewMass::MAX_KG)
                        .clamp_existing_to_range(false)
                        .custom_parser(|text| {
                            let mass = PreviewMass::new(text.trim().parse::<f32>().ok()?)?;
                            Some(f64::from(mass.kilograms()))
                        }),
                )
                .labelled_by(label.id);
            let auto = ui.add_enabled(editing, Button::selectable(current.is_none(), "Auto"));
            if auto.clicked() && current.is_some() {
                Some(None)
            } else if editing && field.changed() {
                PreviewMass::new(kilograms)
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
