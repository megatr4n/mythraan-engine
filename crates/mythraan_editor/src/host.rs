use std::{error::Error, io, path::Path, sync::Arc};

use mythraan_app::{App, Plugin};
use mythraan_core::vfs::DirVfs;
use mythraan_ecs::{Entity, World};
use mythraan_math::transform::Transform;
use mythraan_reflect::RegisterTypeError;
use mythraan_runtime::{
    DeleteStudioProp, PixelRect, StudioCapsule, StudioCapsuleSize, StudioCollider, StudioCursor,
    StudioEvent, StudioFrame, StudioInput, StudioKey, StudioLiftRequest, StudioModifiers,
    StudioOptions, StudioOverlay, StudioPreviewAction, StudioPreviewControl, StudioSceneError,
    StudioSceneRequest, StudioSceneResponse, StudioSphere, StudioView, UiFrame, UiMesh,
    UiTextureUpdate, UiVertex, run_studio_capsule_demo, run_studio_sphere_demo,
    run_studio_with_options,
};

use crate::{
    SceneEdit, collider_overlay,
    panels::{EditorPanels, ViewportInput},
};

/// Registers the studio editor and its reflected inspector.
pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(EditorPanels::new());
    }
}

/// Opens the native editor on the example studio scene.
pub fn run(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    run_with_scene_directory(app, &std::env::current_dir()?)
}

/// Opens the native editor with file commands scoped to an existing directory.
pub fn run_with_scene_directory(
    app: &mut App,
    directory: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    run_with_options(app, directory, None, StudioOptions::default())
}

/// Opens the editor with a mounted directory, optional scene path, and window options.
pub fn run_with_options(
    app: &mut App,
    directory: &Path,
    scene: Option<String>,
    options: StudioOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    let mount = DirVfs::new(directory)?;
    let mut host = Host::take(app)?;
    host.panels.files.mount = Some(Arc::new(mount));
    if let Some(scene) = scene {
        host.panels.files.open(scene).map_err(io::Error::other)?;
    }
    run_studio_with_options(host, options)
}

/// Opens the sphere physics fixture with ordinary Studio preview controls.
pub fn run_sphere_demo(app: &mut App) -> Result<(), Box<dyn Error>> {
    let mut host = Host::take(app)?;
    host.panels.files.demo_only = true;
    run_studio_sphere_demo(host)
}

/// Opens the capsule physics fixture with ordinary Studio preview controls.
pub fn run_capsule_demo(app: &mut App) -> Result<(), Box<dyn Error>> {
    let mut host = Host::take(app)?;
    host.panels.files.demo_only = true;
    run_studio_capsule_demo(host)
}

struct Host {
    panels: EditorPanels,
    modifiers: StudioModifiers,
    view: Option<StudioView>,
    primary_down: bool,
}

impl Host {
    fn take(app: &mut App) -> Result<Self, Box<dyn Error>> {
        let panels = app
            .world_mut()
            .resources_mut()
            .remove::<Result<EditorPanels, RegisterTypeError>>()
            .ok_or_else(|| {
                io::Error::other("register EditorPlugin before launching the studio")
            })??;
        Ok(Self {
            panels,
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        })
    }

    fn finish_import(
        &mut self,
        world: &mut World,
        result: Result<Entity, Box<dyn Error>>,
        format: &str,
    ) {
        let selected = result.and_then(|entity| {
            let edit = SceneEdit::added(world, entity)
                .ok_or_else(|| io::Error::other("could not capture imported placement"));
            if let Err(error) = edit.and_then(|edit| {
                self.panels
                    .history
                    .record_applied(world, edit)
                    .map_err(io::Error::other)
            }) {
                if let Some(mut deletion) = DeleteStudioProp::new(world, entity) {
                    deletion.apply(world);
                } else {
                    world.despawn(entity);
                }
                return Err(error.into());
            }
            Ok(entity)
        });
        match selected {
            Ok(entity) => self.panels.select(entity),
            Err(error) => self
                .panels
                .files
                .show_error(format!("{format} import: {error}")),
        }
    }
}

impl StudioOverlay for Host {
    fn show_colliders(&self) -> bool {
        self.panels.show_colliders()
    }

    fn append_colliders(
        &mut self,
        view: StudioView,
        world: &World,
        active: Option<&[StudioCollider]>,
        ui: &mut UiFrame,
    ) {
        let authored;
        let colliders = if let Some(active) = active {
            active
        } else {
            authored = self.panels.authored_colliders(world);
            &authored
        };
        let context = self.panels.context();
        let scale = context.pixels_per_point();
        let extent = std::array::from_fn(|axis| {
            view.viewport.origin[axis].saturating_add(view.viewport.size[axis])
        });
        let mut shapes = collider_overlay::shapes(view, colliders, scale);
        for (_, (_, pose, role)) in
            world.query::<(&StudioSphere, &Transform, &mythraan_scene::ScenePhysicsRole)>()
        {
            if *role == mythraan_scene::ScenePhysicsRole::Dynamic {
                shapes.extend(collider_overlay::sphere_shapes(view, *pose, scale));
            }
        }
        let automatic = world
            .query::<&mythraan_scene::ScenePhysicsRole>()
            .next()
            .is_none();
        for (entity, (_, pose)) in world.query::<(&StudioCapsule, &Transform)>() {
            let enabled = if automatic {
                self.panels.selected() == Some(entity)
            } else {
                world.get::<mythraan_scene::ScenePhysicsRole>(entity)
                    == Some(&mythraan_scene::ScenePhysicsRole::Dynamic)
            };
            if enabled && let Some(dimensions) = StudioCapsuleSize::for_entity(world, entity) {
                shapes.extend(collider_overlay::capsule_shapes(
                    view, *pose, dimensions, scale,
                ));
            }
        }
        // Paint behind ordinary UI, including menus that overlap the viewport.
        ui.meshes
            .splice(..0, paint_meshes(context, shapes, scale, extent));
    }

    fn replace_surface(&mut self) {
        self.panels.reset_context();
        self.modifiers = StudioModifiers::default();
        self.presented_view(None);
    }

    fn prop_placed(&mut self, world: &World, entity: Entity) {
        if let Some(edit) = SceneEdit::added(world, entity)
            && let Err(error) = self.panels.history.record_applied(world, edit)
        {
            eprintln!("could not record added prop: {error}");
        }
        self.panels.select(entity);
    }

    fn take_outliner_refresh(&mut self) -> bool {
        std::mem::take(&mut self.panels.outliner_refresh)
    }

    fn take_add_sphere(&mut self) -> bool {
        std::mem::take(&mut self.panels.add_sphere)
    }

    fn take_add_capsule(&mut self) -> bool {
        std::mem::take(&mut self.panels.add_capsule)
    }

    fn take_capsule_resize(&mut self) -> Option<(Entity, StudioCapsuleSize)> {
        self.panels.capsule_resize.take()
    }

    fn capsule_resize_failed(&mut self, entity: Entity, message: &str) {
        self.panels.capsule_size_error = Some((entity, message.into()));
    }

    fn close_requested(&mut self) -> bool {
        self.panels.files.close_requested = true;
        false
    }

    fn should_close(&self) -> bool {
        self.panels.files.close
    }

    fn take_preview_action(&mut self) -> Option<StudioPreviewAction> {
        self.panels.simulation_request.take()
    }

    fn take_lift_request(&mut self) -> Option<StudioLiftRequest> {
        self.panels.lift_request.take()
    }

    fn take_preview_control(&mut self) -> Option<StudioPreviewControl> {
        self.panels.preview_control.take()
    }

    fn simulation_active(&mut self, active: bool) {
        self.panels.simulating = active;
        self.panels.paused = false;
        self.panels.preview_control = None;
        self.presented_view(None);
    }

    fn simulation_paused(&mut self, paused: bool) {
        self.panels.paused = paused;
    }

    fn simulation_failed(&mut self, message: &str) {
        self.panels.files.show_error(message.to_owned());
    }

    fn take_scene_request(&mut self) -> Option<StudioSceneRequest> {
        self.panels.files.take_request(!self.panels.simulating)
    }

    fn scene_project(&self) -> Option<&DirVfs> {
        self.panels.files.mount.as_deref()
    }

    fn scene_asset_open_failed(&mut self, error: &str) {
        self.panels.files.asset_open_failed(error);
    }

    fn take_glb_import(&mut self) -> Option<(Arc<DirVfs>, String)> {
        self.panels.files.import.take()
    }

    fn glb_import_finished(&mut self, world: &mut World, result: Result<Entity, Box<dyn Error>>) {
        self.finish_import(world, result, "GLB");
    }

    fn take_textured_import(&mut self) -> Option<(Arc<DirVfs>, String)> {
        self.panels.files.textured_import.take()
    }

    fn textured_import_finished(
        &mut self,
        world: &mut World,
        result: Result<Entity, Box<dyn Error>>,
    ) {
        self.finish_import(world, result, "Textured glTF");
    }

    fn scene_request_finished(&mut self, result: Result<StudioSceneResponse, StudioSceneError>) {
        if matches!(result, Ok(StudioSceneResponse::Replaced)) {
            self.panels.scene_replaced();
            self.presented_view(None);
        }
        if self.panels.files.complete(result) {
            self.panels.history.mark_saved();
        }
    }

    fn presented_view(&mut self, view: Option<StudioView>) {
        self.view = view;
        if view.is_none() {
            self.primary_down = false;
        }
    }

    fn frame(&mut self, mut input: StudioInput<'_>, world: &mut World) -> StudioFrame {
        // Match the 1× reference shell at 1440px. Grow UI scale on larger HiDPI drawables.
        input.scale = input.scale.min((input.extent[0] as f32 / 1440.0).max(1.0));
        if input
            .events
            .iter()
            .any(|event| matches!(event, StudioEvent::CameraCapture))
        {
            self.panels.context().memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }
        let raw = egui_input(&input, &mut self.modifiers);
        let view = self
            .view
            .filter(|view| input.focused && view.viewport.fits(input.extent));
        if view.is_none() {
            self.primary_down = false;
        }
        let viewport = view.map(|view| {
            let click = completed_click(&mut self.primary_down, input.events);
            ViewportInput {
                view,
                click,
                events: input.events,
            }
        });
        let frame = self
            .panels
            .show(raw, world, input.objects, input.fps, viewport);
        if frame.viewport_owns_input {
            self.primary_down = false;
        }
        let context = self.panels.context();
        let scale = frame.output.pixels_per_point;
        let viewport = rect(frame.viewport, scale, input.extent).unwrap_or(PixelRect {
            origin: [0, 0],
            size: [0, 0],
        });
        let cursor = match frame.output.platform_output.cursor_icon {
            egui::CursorIcon::PointingHand
            | egui::CursorIcon::Grab
            | egui::CursorIcon::Grabbing => StudioCursor::Hand,
            egui::CursorIcon::Text => StudioCursor::Text,
            egui::CursorIcon::ResizeHorizontal
            | egui::CursorIcon::ResizeEast
            | egui::CursorIcon::ResizeWest => StudioCursor::Resize,
            _ => StudioCursor::Default,
        };
        let ui = paint(context, frame.output, input.extent);
        StudioFrame {
            ui,
            viewport,
            toggle_grid: frame.toggle_grid,
            add_prop: frame.add_prop,
            wants_keyboard: frame.viewport_owns_input || context.egui_wants_keyboard_input(),
            cursor,
        }
    }
}

fn completed_click(primary_down: &mut bool, events: &[StudioEvent]) -> bool {
    let mut released = false;
    for event in events {
        match event {
            StudioEvent::Primary(_, true) => *primary_down = true,
            StudioEvent::Primary(_, false) => released |= std::mem::take(primary_down),
            StudioEvent::CameraCapture | StudioEvent::PointerGone | StudioEvent::Focus(false) => {
                *primary_down = false;
                released = false;
            }
            _ => {}
        }
    }
    released
}

fn egui_input(input: &StudioInput<'_>, previous: &mut StudioModifiers) -> egui::RawInput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(
                input.extent[0] as f32 / input.scale,
                input.extent[1] as f32 / input.scale,
            ),
        )),
        time: Some(input.time),
        focused: input.focused,
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(input.scale);
    let point = |[x, y]: [f32; 2]| egui::pos2(x / input.scale, y / input.scale);
    let mut current = *previous;
    raw.events
        .extend(input.events.iter().map(|event| match *event {
            StudioEvent::Pointer(pos) => egui::Event::PointerMoved(point(pos)),
            StudioEvent::Primary(pos, pressed) => egui::Event::PointerButton {
                pos: point(pos),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: modifiers(current),
            },
            StudioEvent::PointerGone | StudioEvent::CameraCapture => egui::Event::PointerGone,
            StudioEvent::Scroll([x, y], lines) => {
                let (unit, factor) = if lines {
                    (egui::MouseWheelUnit::Line, 1.0)
                } else {
                    (egui::MouseWheelUnit::Point, input.scale.recip())
                };
                egui::Event::MouseWheel {
                    unit,
                    delta: egui::vec2(x, y) * factor,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: modifiers(current),
                }
            }
            StudioEvent::Key(key, pressed, repeat) => egui::Event::Key {
                key: egui_key(key),
                physical_key: None,
                pressed,
                repeat,
                modifiers: modifiers(current),
            },
            StudioEvent::Text(ref text) => egui::Event::Text(text.clone()),
            StudioEvent::Modifiers(state) => {
                current = state;
                egui::Event::ModifiersChanged(modifiers(state))
            }
            StudioEvent::Focus(focused) => egui::Event::WindowFocused(focused),
        }));
    *previous = current;
    raw
}

fn modifiers(modifiers: StudioModifiers) -> egui::Modifiers {
    egui::Modifiers {
        alt: modifiers.alt,
        ctrl: modifiers.control,
        shift: modifiers.shift,
        mac_cmd: modifiers.command,
        command: modifiers.command,
    }
}

fn egui_key(key: StudioKey) -> egui::Key {
    use egui::Key;
    match key {
        StudioKey::Enter => Key::Enter,
        StudioKey::Escape => Key::Escape,
        StudioKey::Tab => Key::Tab,
        StudioKey::Backspace => Key::Backspace,
        StudioKey::Delete => Key::Delete,
        StudioKey::Home => Key::Home,
        StudioKey::End => Key::End,
        StudioKey::Left => Key::ArrowLeft,
        StudioKey::Right => Key::ArrowRight,
        StudioKey::Up => Key::ArrowUp,
        StudioKey::Down => Key::ArrowDown,
        StudioKey::A => Key::A,
        StudioKey::Z => Key::Z,
    }
}

fn rect(rect: egui::Rect, scale: f32, extent: [u32; 2]) -> Option<PixelRect> {
    PixelRect::from_points(
        [rect.min.x, rect.min.y],
        [rect.max.x, rect.max.y],
        scale,
        extent,
    )
}

fn paint_meshes(
    context: &egui::Context,
    shapes: Vec<egui::epaint::ClippedShape>,
    scale: f32,
    extent: [u32; 2],
) -> impl Iterator<Item = UiMesh> {
    context
        .tessellate(shapes, scale)
        .into_iter()
        .filter_map(move |primitive| {
            let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive else {
                return None;
            };
            let egui::TextureId::Managed(texture) = mesh.texture_id else {
                return None;
            };
            let clip = rect(primitive.clip_rect, scale, extent)?;
            Some(UiMesh {
                texture,
                clip,
                indices: mesh.indices,
                vertices: mesh
                    .vertices
                    .into_iter()
                    .map(|v| UiVertex {
                        position: [v.pos.x * scale, v.pos.y * scale],
                        uv: [v.uv.x, v.uv.y],
                        color: v.color.to_array(),
                    })
                    .collect(),
            })
        })
}

fn paint(context: &egui::Context, mut output: egui::FullOutput, extent: [u32; 2]) -> UiFrame {
    let meshes = paint_meshes(context, output.shapes, output.pixels_per_point, extent).collect();
    let textures = output
        .textures_delta
        .set
        .drain()
        .flat_map(|(id, deltas)| deltas.into_iter().map(move |delta| (id, delta)))
        .filter_map(|(id, delta)| {
            let egui::TextureId::Managed(texture) = id else {
                return None;
            };
            let egui::ImageData::Color(image) = delta.image;
            Some(UiTextureUpdate {
                texture,
                size: image.size.map(|v| v as u32),
                origin: delta.pos.map(|pos| pos.map(|v| v as u32)),
                pixels: image.pixels.iter().map(|pixel| pixel.to_array()).collect(),
            })
        })
        .collect();
    let release = output
        .textures_delta
        .free
        .drain()
        .filter_map(|id| match id {
            egui::TextureId::Managed(id) => Some(id),
            egui::TextureId::User(_) => None,
        })
        .collect();
    UiFrame {
        textures,
        meshes,
        release,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::transform::Transform;
    use mythraan_runtime::{
        STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
    };
    use mythraan_scene::{SceneDocument, SceneObject};

    #[test]
    fn collider_overlay_uses_the_render_view_without_replacing_panel_batches() {
        use mythraan_math::{
            camera::{Camera, reversed_perspective},
            glam::Vec3,
        };
        use mythraan_runtime::StudioColliderRole;

        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        let (mut world, _) = studio_world_from_document(&studio_fixture(Transform {
            translation: Vec3::new(0.0, 1.0, -4.0),
            ..Transform::IDENTITY
        }))
        .unwrap();
        let objects = mythraan_runtime::studio_outliner(&world);
        let mut frame = host.frame(
            StudioInput {
                extent: [1440, 900],
                scale: 1.0,
                focused: true,
                time: 0.0,
                fps: None,
                events: &[],
                objects: &objects,
            },
            &mut world,
        );
        assert!(!host.show_colliders());
        let old = StudioView {
            camera: Camera::looking_at(Vec3::Y * 0.5, Vec3::new(0.0, 0.7, -4.0), 3.0).unwrap(),
            projection: reversed_perspective(60.0_f32.to_radians(), 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [1, 2],
                size: [600, 300],
            },
        };
        let next = StudioView {
            camera: Camera::looking_at(Vec3::new(0.5, 0.8, 0.0), Vec3::new(0.25, 0.7, -4.0), 3.0)
                .unwrap(),
            viewport: PixelRect {
                origin: [19, 37],
                size: [800, 400],
            },
            ..old
        };
        let collider =
            StudioCollider::authored(&world, objects[0].0, StudioColliderRole::Dynamic).unwrap();
        let ui_batches = frame.ui.meshes.len();
        let first_panel_clip = frame.ui.meshes[0].clip;
        host.presented_view(Some(old));
        host.append_colliders(next, &world, Some(&[collider]), &mut frame.ui);
        let overlay_batches = frame.ui.meshes.len() - ui_batches;
        assert!(overlay_batches > 0);
        assert!(
            frame.ui.meshes[..overlay_batches]
                .iter()
                .all(|mesh| mesh.clip == next.viewport)
        );
        assert_eq!(frame.ui.meshes[overlay_batches].clip, first_panel_clip);
        let vertex = frame.ui.meshes[0].vertices[0].position;
        let mut old_ui = UiFrame::default();
        host.append_colliders(
            StudioView {
                viewport: next.viewport,
                ..old
            },
            &world,
            Some(&[collider]),
            &mut old_ui,
        );
        assert_ne!(old_ui.meshes[0].vertices[0].position, vertex);

        let mut empty_active_group = UiFrame::default();
        host.append_colliders(next, &world, Some(&[]), &mut empty_active_group);
        assert!(empty_active_group.meshes.is_empty());
    }

    fn studio_fixture(transform: Transform) -> SceneDocument {
        SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Cube".to_owned(),
                transform: transform.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap()
    }

    #[test]
    fn live_history_records_placement_and_resets_on_scene_replacement() {
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        let (mut world, _resources) =
            studio_world_from_document(&studio_fixture(Transform::IDENTITY)).unwrap();
        let entity = world.query::<&Transform>().next().unwrap().0;
        host.prop_placed(&world, entity);
        assert!(host.panels.history.undo(&mut world).unwrap());
        assert!(!world.is_alive(entity));
        assert!(host.panels.history.redo(&mut world).unwrap());
        host.scene_request_finished(Err(StudioSceneError::Hierarchy(7)));
        assert!(host.panels.history.can_undo());
        host.scene_request_finished(Ok(StudioSceneResponse::Replaced));
        assert!(!host.panels.history.can_undo());
        assert!(!host.panels.history.is_dirty());
    }

    #[test]
    fn project_asset_open_failure_preserves_the_active_worlds_dirty_history() {
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        let (mut world, _resources) =
            studio_world_from_document(&studio_fixture(Transform::IDENTITY)).unwrap();
        let object = world.query::<&Transform>().next().unwrap().0;
        host.prop_placed(&world, object);

        host.scene_asset_open_failed("missing project asset");
        assert!(host.panels.files.busy());
        assert!(host.panels.history.is_dirty());
        assert!(world.is_alive(object));
        assert!(host.panels.history.undo(&mut world).unwrap());
        assert!(!world.is_alive(object));
    }

    #[test]
    fn import_completion_reports_failures_and_records_one_undoable_placement() {
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        let (mut world, _resources) =
            studio_world_from_document(&studio_fixture(Transform::IDENTITY)).unwrap();
        let original = world.query::<&Transform>().next().unwrap().0;
        host.glb_import_finished(&mut world, Err(io::Error::other("missing GLB").into()));
        assert!(host.panels.files.busy());
        assert!(!host.panels.history.is_dirty());
        assert!(world.is_alive(original));

        let partial = world.spawn().unwrap();
        host.glb_import_finished(&mut world, Ok(partial));
        assert!(!world.is_alive(partial));
        assert!(!host.panels.history.can_undo());

        host.glb_import_finished(&mut world, Ok(original));
        assert!(host.panels.history.is_dirty());
        assert!(host.panels.history.undo(&mut world).unwrap());
        assert!(!host.panels.history.can_undo());
        assert!(!world.is_alive(original));
        assert!(host.panels.history.redo(&mut world).unwrap());
        let restored = world.query::<&Transform>().next().unwrap().0;
        assert_ne!(restored, original);
    }

    #[test]
    fn live_history_shortcuts_refresh_outliner_and_reach_the_saved_revision() {
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        let (mut world, _resources) =
            studio_world_from_document(&studio_fixture(Transform::IDENTITY)).unwrap();
        let before = mythraan_runtime::studio_outliner(&world);
        let entity = before[0].0;
        host.prop_placed(&world, entity);
        host.panels.history.mark_saved();
        for shift in [false, true] {
            host.frame(
                StudioInput {
                    extent: [960, 540],
                    scale: 1.0,
                    focused: true,
                    time: f64::from(u8::from(shift)),
                    fps: None,
                    events: &[
                        StudioEvent::Modifiers(StudioModifiers {
                            command: true,
                            shift,
                            ..Default::default()
                        }),
                        StudioEvent::Key(StudioKey::Z, true, false),
                        StudioEvent::Key(StudioKey::Z, false, false),
                        StudioEvent::Modifiers(StudioModifiers::default()),
                    ],
                    objects: if shift { &[] } else { &before },
                },
                &mut world,
            );
            assert!(host.take_outliner_refresh());
            assert!(!host.take_outliner_refresh());
            assert!(!world.is_alive(entity));
            assert_eq!(host.panels.history.is_dirty(), !shift);
            let objects = mythraan_runtime::studio_outliner(&world);
            if shift {
                assert_eq!(objects.len(), 1);
                assert_eq!(objects[0].1, before[0].1);
                assert_ne!(objects[0].0, entity);
                assert_eq!(
                    world.get::<Transform>(objects[0].0),
                    Some(&Transform::IDENTITY)
                );
            } else {
                assert!(objects.is_empty());
            }
        }
    }

    #[test]
    fn simulation_preserves_the_selected_pose_and_both_history_branches() {
        use mythraan_math::glam::Vec3;

        let initial = Transform {
            translation: Vec3::Y * 1.5,
            ..Transform::IDENTITY
        };
        let authored = Transform {
            translation: Vec3::Y * 2.0,
            ..initial
        };
        let later = Transform {
            translation: Vec3::Y * 3.0,
            ..initial
        };
        let (mut world, _) = studio_world_from_document(&studio_fixture(initial)).unwrap();
        let objects = mythraan_runtime::studio_outliner(&world);
        let entity = objects[0].0;
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        host.panels.select(entity);
        for (before, after) in [(initial, authored), (authored, later)] {
            let edit = SceneEdit::transform(&world, entity, before, after).unwrap();
            assert!(host.panels.history.execute(&mut world, edit).is_ok());
            if after == authored {
                host.panels.history.mark_saved();
            }
        }
        assert!(host.panels.history.undo(&mut world).unwrap());
        assert_eq!(world.get::<Transform>(entity), Some(&authored));
        host.simulation_active(true);
        for (frame, (paused, shift)) in
            (0..).zip([(false, false), (false, true), (true, false), (true, true)])
        {
            host.simulation_paused(paused);
            host.frame(
                StudioInput {
                    extent: [960, 540],
                    scale: 1.0,
                    focused: true,
                    time: f64::from(frame),
                    fps: None,
                    events: &[
                        StudioEvent::Modifiers(StudioModifiers {
                            command: true,
                            shift,
                            ..Default::default()
                        }),
                        StudioEvent::Key(StudioKey::Z, true, false),
                        StudioEvent::Key(StudioKey::Z, false, false),
                        StudioEvent::Modifiers(StudioModifiers::default()),
                    ],
                    objects: &objects,
                },
                &mut world,
            );
            assert_eq!(world.get::<Transform>(entity), Some(&authored));
            assert!(host.panels.history.can_undo());
            assert!(host.panels.history.can_redo());
            assert!(!host.panels.history.is_dirty());
        }
        host.panels.preview_control = Some(StudioPreviewControl::Step);
        host.simulation_active(false);
        assert!(!host.panels.paused);
        assert_eq!(host.take_preview_control(), None);
        assert!(host.panels.history.redo(&mut world).unwrap());
        assert_eq!(world.get::<Transform>(entity), Some(&later));
    }

    #[test]
    fn scene_notification_discards_pending_click_only_on_replacement() {
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: true,
        };
        host.scene_request_finished(Err(StudioSceneError::Hierarchy(7)));
        assert!(host.primary_down);
        host.scene_request_finished(Ok(StudioSceneResponse::Replaced));
        assert!(!host.primary_down);
    }

    #[test]
    fn viewport_drag_moves_only_the_grabbed_axis_and_handles_escape_and_release() {
        use mythraan_math::{
            camera::{Camera, reversed_perspective},
            glam::Vec3,
            transform::Transform,
        };

        const SCALE: f32 = 1.25;
        let mut host = Host {
            panels: EditorPanels::new().unwrap(),
            modifiers: StudioModifiers::default(),
            view: None,
            primary_down: false,
        };
        let start = Transform {
            translation: Vec3::new(0.0, 1.0, -4.0),
            ..Transform::IDENTITY
        };
        let (mut world, _resources) = studio_world_from_document(&studio_fixture(start)).unwrap();
        let entity = world.query::<&Transform>().next().unwrap().0;
        let objects = [(entity, "Cube".to_owned())];
        let render = |host: &mut Host, world: &mut World, events: &[StudioEvent]| {
            host.frame(
                StudioInput {
                    extent: [1800, 1080],
                    scale: SCALE,
                    focused: true,
                    time: 0.0,
                    fps: None,
                    events,
                    objects: &objects,
                },
                world,
            )
        };
        let viewport = render(&mut host, &mut world, &[]).viewport;
        let [width, height] = viewport.size;
        let view = StudioView {
            camera: Camera::looking_at(Vec3::new(4.0, 4.0, 2.0), start.translation, 3.0).unwrap(),
            projection: reversed_perspective(
                60.0_f32.to_radians(),
                width as f32 / height as f32,
                0.1,
            )
            .unwrap(),
            viewport,
        };
        host.presented_view(Some(view));
        let axis = crate::translation::handles(view, start.translation, SCALE)[0].unwrap();
        let pixel = |offset: f32| ((axis.origin + axis.direction * offset) * SCALE).to_array();
        let [press, motion, release] = [39.0, 72.0, 94.0].map(pixel);
        render(&mut host, &mut world, &[]);
        assert!(
            render(
                &mut host,
                &mut world,
                &[
                    StudioEvent::Pointer(press),
                    StudioEvent::Primary(press, true)
                ]
            )
            .wants_keyboard
        );
        assert!(render(&mut host, &mut world, &[StudioEvent::Pointer(motion)]).wants_keyboard);
        let moved = *world.get::<Transform>(entity).unwrap();
        assert!(moved.translation.x > start.translation.x);
        assert!(!host.panels.history.is_dirty());
        assert_eq!(moved.translation.y, start.translation.y);
        assert_eq!(moved.translation.z, start.translation.z);
        render(
            &mut host,
            &mut world,
            &[
                StudioEvent::Key(StudioKey::Escape, true, false),
                StudioEvent::Pointer(release),
            ],
        );
        assert_eq!(world.get::<Transform>(entity), Some(&start));
        assert!(!host.panels.history.is_dirty());
        render(
            &mut host,
            &mut world,
            &[StudioEvent::Primary(release, false)],
        );

        render(
            &mut host,
            &mut world,
            &[
                StudioEvent::Pointer(press),
                StudioEvent::Primary(press, true),
            ],
        );
        render(
            &mut host,
            &mut world,
            &[StudioEvent::Primary(release, false)],
        );
        let committed = *world.get::<Transform>(entity).unwrap();
        assert!(committed.translation.x > moved.translation.x);
        assert!(host.panels.history.is_dirty());
        assert!(!render(&mut host, &mut world, &[]).wants_keyboard);
        render(
            &mut host,
            &mut world,
            &[
                StudioEvent::Pointer(press),
                StudioEvent::Key(StudioKey::Escape, true, false),
            ],
        );
        assert_eq!(world.get::<Transform>(entity), Some(&committed));
        assert!(host.panels.history.undo(&mut world).unwrap());
        assert_eq!(world.get::<Transform>(entity), Some(&start));
        assert!(!host.panels.history.can_undo());
        assert!(host.panels.history.redo(&mut world).unwrap());
        assert_eq!(world.get::<Transform>(entity), Some(&committed));
    }

    #[test]
    fn camera_capture_and_focus_loss_cancel_an_unfinished_click() {
        for cancel in [
            StudioEvent::CameraCapture,
            StudioEvent::Focus(false),
            StudioEvent::PointerGone,
        ] {
            let mut down = false;
            let [press, release] = [
                StudioEvent::Primary([100.0, 100.0], true),
                StudioEvent::Primary([100.0, 100.0], false),
            ];
            assert!(!completed_click(&mut down, &[press]));
            assert!(down);
            assert!(!completed_click(&mut down, &[cancel]));
            assert!(!completed_click(&mut down, &[release]));
        }
        let mut down = true;
        assert!(completed_click(
            &mut down,
            &[StudioEvent::Primary([100.0, 100.0], false)]
        ));
        assert!(!down);
    }

    #[test]
    fn retina_input_uses_points_and_preserves_modifier_event_order() {
        let command = StudioModifiers {
            command: true,
            ..StudioModifiers::default()
        };
        let events = [
            StudioEvent::Pointer([300.0, 40.0]),
            StudioEvent::Modifiers(command),
            StudioEvent::Key(StudioKey::A, true, false),
            StudioEvent::Modifiers(StudioModifiers::default()),
            StudioEvent::Primary([300.0, 40.0], true),
        ];
        let input = StudioInput {
            extent: [1920, 1080],
            scale: 2.0,
            focused: true,
            time: 0.5,
            fps: None,
            events: &events,
            objects: &[],
        };
        let raw = egui_input(&input, &mut StudioModifiers::default());
        let screen = raw.screen_rect.unwrap();
        assert_eq!(screen.size(), egui::vec2(960.0, 540.0));
        assert!(matches!(
            raw.events.as_slice(),
            [
                egui::Event::PointerMoved(pos),
                egui::Event::ModifiersChanged(_),
                egui::Event::Key { modifiers: keys, .. },
                egui::Event::ModifiersChanged(_),
                egui::Event::PointerButton { modifiers: pointer, .. },
            ] if *pos == egui::pos2(150.0, 20.0) && keys.mac_cmd && !pointer.mac_cmd
        ));
    }
}
