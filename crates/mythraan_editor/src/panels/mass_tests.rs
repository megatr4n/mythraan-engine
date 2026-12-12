use mythraan_math::glam::Vec3;
use mythraan_runtime::{
    STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, StudioBodyMotion, studio_world_from_document,
};
use mythraan_scene::{SceneDocument, SceneObject};

use super::*;

fn scene() -> (World, Vec<(Entity, String)>) {
    let surface = ScenePhysicsSurface::new(0.35, 0.6).unwrap();
    let objects = [1, 2]
        .map(|id| SceneObject {
            id,
            name: format!("Cube {id}"),
            transform: Transform {
                translation: Vec3::new((id - 1) as f32 * 2.0, 0.375, 0.0),
                scale: Vec3::splat(0.75),
                ..Transform::IDENTITY
            }
            .into(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        })
        .to_vec();
    let document = SceneDocument::new(3, objects)
        .unwrap()
        .with_physics_surfaces([(1, surface)])
        .unwrap();
    let (world, _) = studio_world_from_document(&document).unwrap();
    let rows = studio_outliner(&world);
    (world, rows)
}

#[test]
fn mass_overrides_are_per_prop_and_reject_old_targets() {
    let (mut world, rows) = scene();
    let first = rows[0].0;
    let other = rows[1].0;
    let light = ScenePhysicsMass::new(0.125);
    let heavy = ScenePhysicsMass::new(2.0);
    let mut settings = SceneEdit::physics_mass(&world, first, light).unwrap();
    assert!(settings.apply(&mut world));
    assert!(
        SceneEdit::physics_mass(&world, other, heavy)
            .unwrap()
            .apply(&mut world)
    );
    assert_eq!(world.get::<ScenePhysicsMass>(first).copied(), light);
    assert_eq!(world.get::<ScenePhysicsMass>(other).copied(), heavy);
    let (mut replacement, replacement_rows) = scene();
    assert_eq!(replacement_rows[0].0, first);
    assert!(!settings.revert(&mut replacement));
    assert!(replacement.get::<ScenePhysicsMass>(first).is_none());
    assert!(world.despawn(first));
    let reused = world.spawn().unwrap();
    assert_eq!(reused.index(), first.index());
    assert!(!settings.revert(&mut world));
    assert!(world.get::<ScenePhysicsMass>(reused).is_none());
    assert_eq!(world.get::<ScenePhysicsMass>(other).copied(), heavy);
    assert!(
        SceneEdit::physics_mass(&world, other, None)
            .unwrap()
            .apply(&mut world)
    );
    assert!(world.get::<ScenePhysicsMass>(other).is_none());
}

#[test]
fn mass_inspector_preserves_authored_coefficients_and_locks_during_preview() {
    let (mut world, rows) = scene();
    let cube = rows[0].0;
    let mut panels = EditorPanels::new().unwrap();
    panels.select(cube);
    let draw = |panels: &mut EditorPanels, world: &mut World, events| {
        panels
            .show(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                    events,
                    ..Default::default()
                },
                world,
                &rows,
                None,
                None,
            )
            .output
    };
    let click = |panels: &mut EditorPanels, world: &mut World, label, value| {
        let output = draw(panels, world, vec![]);
        let origin = super::tests::find_text(&output.shapes, |text, _| text == label).unwrap();
        let point = super::tests::find_text(&output.shapes, |text, position| {
            text == value && (position.y - origin.y).abs() < 8.0
        })
        .unwrap();
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            draw(
                panels,
                world,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
    };
    let enter = |panels: &mut EditorPanels, world: &mut World, shown, typed: &str| {
        click(panels, world, "Mass (kg)", shown);
        if !typed.is_empty() {
            draw(panels, world, vec![egui::Event::Text(typed.into())])
                .drop_without_applying_deltas();
        }
        draw(
            panels,
            world,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        )
        .drop_without_applying_deltas();
    };
    assert_eq!(world.get::<ScenePhysicsMass>(cube).copied(), None);
    let surface = *world.get::<ScenePhysicsSurface>(cube).unwrap();
    enter(&mut panels, &mut world, "0.422", "");
    assert!(world.get::<ScenePhysicsMass>(cube).is_none());
    assert!(!panels.history.is_dirty());
    click(&mut panels, &mut world, "Mass (kg)", "Auto");
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube).copied(),
        ScenePhysicsMass::new(0.421875)
    );
    assert!(panels.history.undo(&mut world).unwrap());
    assert!(!panels.history.is_dirty());
    enter(&mut panels, &mut world, "0.422", "0.125");
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube).copied(),
        ScenePhysicsMass::new(0.125)
    );
    assert!(panels.history.is_dirty());
    assert_eq!(world.get::<ScenePhysicsSurface>(cube), Some(&surface));

    let edited = ScenePhysicsSurface::new(0.8, 0.0).unwrap();
    let command = SceneEdit::physics_surface(&world, cube, edited).unwrap();
    panels.history.execute(&mut world, command).unwrap();
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube).copied(),
        ScenePhysicsMass::new(0.125)
    );
    panels.queue_simulation(&world);
    assert!(matches!(
        panels.simulation_request.take(),
        Some(StudioPreviewAction::Start(entities))
            if entities == [(cube, StudioBodyMotion::Dynamic)]
    ));

    panels.history.mark_saved();
    for invalid in ["0.09", "NaN", "101", "0.125"] {
        enter(&mut panels, &mut world, "0.125", invalid);
        assert_eq!(
            world.get::<ScenePhysicsMass>(cube).copied(),
            ScenePhysicsMass::new(0.125)
        );
    }
    assert!(!panels.history.is_dirty());
    panels.simulating = true;
    for paused in [false, true] {
        panels.paused = paused;
        enter(&mut panels, &mut world, "0.125", "2");
        click(&mut panels, &mut world, "Mass (kg)", "Auto");
        assert_eq!(
            world.get::<ScenePhysicsMass>(cube).copied(),
            ScenePhysicsMass::new(0.125)
        );
    }
    panels.simulating = false;
    panels.paused = false;
    click(&mut panels, &mut world, "Mass (kg)", "Auto");
    assert_eq!(world.get::<ScenePhysicsMass>(cube).copied(), None);
    assert_eq!(world.get::<ScenePhysicsSurface>(cube), Some(&edited));
    assert!(panels.history.is_dirty());
    assert!(panels.history.undo(&mut world).unwrap());
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube).copied(),
        ScenePhysicsMass::new(0.125)
    );
    assert!(!panels.history.is_dirty());
    assert!(panels.history.redo(&mut world).unwrap());
    assert!(world.get::<ScenePhysicsMass>(cube).is_none());
    enter(&mut panels, &mut world, "0.422", "2");
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube).copied(),
        ScenePhysicsMass::new(2.0)
    );
    world.get_mut::<Transform>(cube).unwrap().scale = Vec3::ONE;
    let output = draw(&mut panels, &mut world, vec![]);
    let origin = super::tests::find_text(&output.shapes, |text, _| text == "Mass (kg)").unwrap();
    assert!(
        super::tests::find_text(&output.shapes, |text, position| {
            text == "2.000" && (position.y - origin.y).abs() < 8.0
        })
        .is_some()
    );
    output.drop_without_applying_deltas();
    let (replacement, replacement_rows) = scene();
    panels.scene_replaced();
    assert!(
        replacement
            .get::<ScenePhysicsMass>(replacement_rows[0].0)
            .is_none()
    );
}

#[test]
fn capsule_inspector_queues_valid_pairs_and_locks_during_preview() {
    use mythraan_runtime::{STUDIO_CAPSULE_MESH_ID, StudioCapsuleSize};

    let document = SceneDocument::new(
        2,
        vec![SceneObject {
            id: 1,
            name: "Capsule 1".into(),
            transform: Transform {
                translation: Vec3::Y,
                ..Transform::IDENTITY
            }
            .into(),
            mesh: STUDIO_CAPSULE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        }],
    )
    .unwrap();
    let (mut world, _) = studio_world_from_document(&document).unwrap();
    let rows = studio_outliner(&world);
    let capsule = rows[0].0;
    let pose = *world.get::<Transform>(capsule).unwrap();
    let mut panels = EditorPanels::new().unwrap();
    panels.select(capsule);
    let draw = |panels: &mut EditorPanels, world: &mut World, events| {
        panels
            .show(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                    events,
                    ..Default::default()
                },
                world,
                &rows,
                None,
                None,
            )
            .output
    };
    let enter = |panels: &mut EditorPanels, world: &mut World, field, shown, value: &str| {
        let output = draw(panels, world, vec![]);
        let row = super::tests::find_text(&output.shapes, |text, _| text == field).unwrap();
        let point = super::tests::find_text(&output.shapes, |text, position| {
            text == shown && (position.y - row.y).abs() < 8.0
        })
        .unwrap();
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            draw(
                panels,
                world,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        draw(panels, world, vec![egui::Event::Text(value.into())]).drop_without_applying_deltas();
        draw(
            panels,
            world,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        )
        .drop_without_applying_deltas();
    };
    enter(&mut panels, &mut world, "Radius · m", "0.30", "0.45");
    let expected = StudioCapsuleSize::new(0.45, 1.50).unwrap();
    assert_eq!(panels.capsule_resize.take(), Some((capsule, expected)));
    world.insert(capsule, expected).unwrap();
    enter(&mut panels, &mut world, "Height · m", "1.50", "0.50");
    assert_eq!(panels.capsule_resize.take(), None);
    let output = draw(&mut panels, &mut world, vec![]);
    assert!(
        super::tests::find_text(&output.shapes, |text, _| {
            text.contains("Height must be")
        })
        .is_some()
    );
    output.drop_without_applying_deltas();

    panels.simulating = true;
    for paused in [false, true] {
        panels.paused = paused;
        enter(&mut panels, &mut world, "Height · m", "1.50", "1.60");
        assert_eq!(panels.capsule_resize.take(), None);
    }
    panels.simulating = false;
    panels.paused = false;
    enter(&mut panels, &mut world, "Height · m", "1.50", "1.60");
    assert_eq!(
        panels.capsule_resize.take(),
        Some((capsule, StudioCapsuleSize::new(0.45, 1.60).unwrap()))
    );
    assert_eq!(world.get::<Transform>(capsule), Some(&pose));
    assert!(!panels.history.is_dirty());
}
