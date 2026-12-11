use std::collections::HashMap;

use egui::{DragValue, RichText};
use mythraan_ecs::{Entity, World};
use mythraan_runtime::{Friction, PreviewSurface, Restitution, StudioTarget};

#[derive(Default)]
pub(super) struct Settings {
    values: HashMap<Entity, (StudioTarget, PreviewSurface)>,
}

impl Settings {
    pub(super) fn get(&self, world: &World, entity: Entity) -> PreviewSurface {
        self.values
            .get(&entity)
            .filter(|(target, _)| target.resolve(world) == Some(entity))
            .map_or_else(PreviewSurface::default, |(_, value)| *value)
    }

    pub(super) fn prune(&mut self, world: &World) {
        self.values.retain(|entity, _| world.is_alive(*entity));
    }

    fn set(&mut self, world: &World, entity: Entity, value: PreviewSurface) {
        if value == PreviewSurface::default() {
            self.values.remove(&entity);
        } else if let Some(target) = StudioTarget::capture(world, entity) {
            self.values.insert(entity, (target, value));
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, world: &World, entity: Entity, editing: bool) {
        ui.separator();
        ui.label(RichText::new("Physics Preview").small().strong());
        let current = self.get(world, entity);
        let restitution = show_coefficient(
            ui,
            ("restitution", entity),
            "Restitution",
            current.restitution.get(),
            editing,
        )
        .and_then(Restitution::new)
        .unwrap_or(current.restitution);
        let friction = show_coefficient(
            ui,
            ("friction", entity),
            "Friction",
            current.friction.get(),
            editing,
        )
        .and_then(Friction::new)
        .unwrap_or(current.friction);
        let surface = PreviewSurface {
            restitution,
            friction,
        };
        if surface != current {
            self.set(world, entity, surface);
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
        let bounce = PreviewSurface {
            restitution: Restitution::new(0.6).unwrap(),
            ..PreviewSurface::default()
        };
        settings.set(&world, entity, bounce);
        assert_eq!(settings.get(&world, entity), bounce);

        let (replacement, _) = studio_world_from_document(&document).unwrap();
        assert_eq!(studio_outliner(&replacement)[0].0, entity);
        assert_eq!(
            settings.get(&replacement, entity),
            PreviewSurface::default()
        );

        assert!(world.despawn(entity));
        let reused = world.spawn().unwrap();
        assert_eq!(reused.index(), entity.index());
        assert_eq!(settings.get(&world, reused), PreviewSurface::default());
        settings.prune(&world);
        assert!(settings.values.is_empty());
    }
}
