use std::collections::HashMap;

use egui::{DragValue, RichText};
use mythraan_ecs::{Entity, World};
use mythraan_runtime::{Restitution, StudioTarget};

#[derive(Default)]
pub(super) struct Settings {
    values: HashMap<Entity, (StudioTarget, Restitution)>,
}

impl Settings {
    pub(super) fn get(&self, world: &World, entity: Entity) -> Restitution {
        self.values
            .get(&entity)
            .filter(|(target, _)| target.resolve(world) == Some(entity))
            .map_or_else(Restitution::default, |(_, value)| *value)
    }

    pub(super) fn prune(&mut self, world: &World) {
        self.values.retain(|entity, _| world.is_alive(*entity));
    }

    fn set(&mut self, world: &World, entity: Entity, value: Restitution) {
        if value == Restitution::default() {
            self.values.remove(&entity);
        } else if let Some(target) = StudioTarget::capture(world, entity) {
            self.values.insert(entity, (target, value));
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, world: &World, entity: Entity, editing: bool) {
        ui.separator();
        ui.label(RichText::new("Physics Preview").small().strong());
        if let Some(value) = show_coefficient(
            ui,
            ("restitution", entity),
            "Restitution",
            self.get(world, entity).get(),
            editing,
        )
        .and_then(Restitution::new)
        {
            self.set(world, entity, value);
        }
    }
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
                    DragValue::new(&mut coefficient)
                        .range(0.0..=1.0)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .update_while_editing(false)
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

#[cfg(test)]
mod tests {
    use mythraan_math::transform::Transform;
    use mythraan_runtime::{
        STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_outliner,
        studio_world_from_document,
    };
    use mythraan_scene::{SceneDocument, SceneObject};

    use super::*;

    #[test]
    fn preview_restitution_never_follows_a_different_world_or_reused_slot() {
        let document = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Cube".into(),
                transform: Transform::IDENTITY.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let entity = studio_outliner(&world)[0].0;
        let mut settings = Settings::default();
        let bounce = Restitution::new(0.6).unwrap();
        settings.set(&world, entity, bounce);
        assert_eq!(settings.get(&world, entity), bounce);

        let (replacement, _) = studio_world_from_document(&document).unwrap();
        assert_eq!(studio_outliner(&replacement)[0].0, entity);
        assert_eq!(settings.get(&replacement, entity), Restitution::default());

        assert!(world.despawn(entity));
        let reused = world.spawn().unwrap();
        assert_eq!(reused.index(), entity.index());
        assert_eq!(settings.get(&world, reused), Restitution::default());
        settings.prune(&world);
        assert!(settings.values.is_empty());
    }
}
