use egui::{
    Align2, Button, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Panel,
    Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, WidgetInfo, pos2, vec2,
};
use mythraan_ecs::{Entity, World};
use mythraan_math::{
    glam::Vec2,
    transform::{GlobalTransform, Transform},
};
use mythraan_reflect::{RegisterTypeError, TypeRegistry};
use mythraan_runtime::{
    PixelRect, StudioBodyMotion, StudioCapsule, StudioCapsuleSize, StudioCollider,
    StudioColliderRole, StudioEvent, StudioKey, StudioLiftRequest, StudioPreviewAction,
    StudioPreviewControl, StudioProp, StudioSimulationUnavailable, StudioSphere, StudioView,
    studio_imported_bounds, studio_outliner, validate_studio_collider, validate_studio_simulation,
};
use mythraan_scene::{ScenePhysicsMass, ScenePhysicsRole as SimulationRole, ScenePhysicsSurface};

use crate::{
    SceneEdit, SceneHistory, picking,
    preview::{BAR, BORDER, Layout as WorkspaceLayout, PANEL, TOP},
    scene_files::SceneFiles,
};

mod gizmo;
mod history_controls;
mod inspector;
mod physics_preview;
mod preview_mass;

#[cfg(test)]
mod mass_tests;

const FIELD: Color32 = Color32::from_rgb(0x0d, 0x0e, 0x11);
const HEADER: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x22);
const HOVER: Color32 = Color32::from_rgb(0x20, 0x23, 0x29);
const SELECTED: Color32 = Color32::from_rgb(0x28, 0x2c, 0x34);
const TEXT: Color32 = Color32::from_rgb(0xe2, 0xe4, 0xe8);
const MUTED: Color32 = Color32::from_rgb(0x8b, 0x90, 0x9a);
const ACCENT: Color32 = Color32::from_rgb(0x26, 0x80, 0xeb);

/// The result of displaying the editor panels for one frame.
pub(crate) struct PanelFrame {
    /// egui output for the editor's own window and painting integration.
    pub output: egui::FullOutput,
    /// Visible area of the 3D scene in points.
    pub viewport: Rect,
    /// Whether the grid control was clicked.
    pub toggle_grid: bool,
    /// Prop requested from the toolbar.
    pub add_prop: Option<StudioProp>,
    /// Whether a viewport drag claimed the camera input this frame.
    pub viewport_owns_input: bool,
}

/// Ordered native input and the camera from the last presented viewport.
#[derive(Clone, Copy)]
pub(crate) struct ViewportInput<'a> {
    pub view: StudioView,
    pub click: bool,
    pub events: &'a [StudioEvent],
}

/// Scene panels, object selection, and transform inspector.
pub(crate) struct EditorPanels {
    context: egui::Context,
    registry: TypeRegistry,
    selected: Option<Entity>,
    select_on_open: bool,
    pub(crate) history: SceneHistory,
    history_action: Option<history_controls::Action>,
    pub(crate) outliner_refresh: bool,
    pub(crate) add_sphere: bool,
    pub(crate) add_capsule: bool,
    pub(crate) capsule_resize: Option<(Entity, StudioCapsuleSize)>,
    pub(crate) capsule_size_error: Option<(Entity, String)>,
    pub(crate) files: SceneFiles,
    pub(crate) simulating: bool,
    pub(crate) paused: bool,
    pub(crate) preview_control: Option<StudioPreviewControl>,
    pub(crate) simulation_request: Option<StudioPreviewAction>,
    pub(crate) lift_request: Option<StudioLiftRequest>,
    show_colliders: bool,
    object_filter: String,
    gizmo: gizmo::Gizmo,
    inspector_draft: Option<inspector::Draft>,
    viewport_focused: bool,
}

impl EditorPanels {
    /// Initializes the original theme and registers the reflected transform fields.
    pub fn new() -> Result<Self, RegisterTypeError> {
        let mut registry = TypeRegistry::new();
        inspector::register(&mut registry)?;
        registry.register::<SimulationRole>()?;
        Ok(Self {
            context: themed_context(),
            registry,
            selected: None,
            select_on_open: true,
            history: SceneHistory::default(),
            history_action: None,
            outliner_refresh: false,
            add_sphere: false,
            add_capsule: false,
            capsule_resize: None,
            capsule_size_error: None,
            files: SceneFiles::default(),
            simulating: false,
            paused: false,
            preview_control: None,
            simulation_request: None,
            lift_request: None,
            show_colliders: false,
            object_filter: String::new(),
            gizmo: gizmo::Gizmo::default(),
            inspector_draft: None,
            viewport_focused: false,
        })
    }

    pub(crate) const fn selected(&self) -> Option<Entity> {
        self.selected
    }

    pub(crate) fn select(&mut self, entity: Entity) {
        self.selected = Some(entity);
    }

    pub(crate) fn scene_replaced(&mut self) {
        self.capsule_resize = None;
        self.capsule_size_error = None;
        self.simulating = false;
        self.paused = false;
        self.preview_control = None;
        self.simulation_request = None;
        self.lift_request = None;
        self.selected = None;
        self.history = SceneHistory::default();
        self.history_action = None;
        self.outliner_refresh = false;
        self.select_on_open = false;
        self.gizmo = gizmo::Gizmo::default();
        self.inspector_draft = None;
        self.viewport_focused = false;
        self.context.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
    }

    pub(crate) fn reset_context(&mut self) {
        self.capsule_resize = None;
        self.capsule_size_error = None;
        self.context = themed_context();
        self.history = SceneHistory::default();
        self.history_action = None;
        self.outliner_refresh = false;
        self.gizmo = gizmo::Gizmo::default();
        self.inspector_draft = None;
        self.viewport_focused = false;
        self.simulating = false;
        self.paused = false;
        self.preview_control = None;
        self.simulation_request = None;
        self.lift_request = None;
    }

    /// Borrows the retained context for tessellation and focus queries.
    pub const fn context(&self) -> &egui::Context {
        &self.context
    }

    pub(crate) const fn show_colliders(&self) -> bool {
        self.show_colliders
    }

    pub(crate) fn authored_colliders(&self, world: &World) -> Vec<StudioCollider> {
        let mut roles = world.query::<&SimulationRole>().peekable();
        if roles.peek().is_none() {
            return self
                .selected
                .and_then(|entity| {
                    StudioCollider::authored(world, entity, StudioColliderRole::Dynamic)
                })
                .into_iter()
                .collect();
        }
        roles
            .filter_map(|(entity, role)| {
                let role = match role {
                    SimulationRole::Dynamic => StudioColliderRole::Dynamic,
                    SimulationRole::Static => StudioColliderRole::Static,
                    SimulationRole::Lift => StudioColliderRole::Lift,
                };
                StudioCollider::authored(world, entity, role)
            })
            .collect()
    }

    fn queue_simulation(&mut self, world: &World) {
        if self.simulating {
            self.simulation_request = Some(StudioPreviewAction::Stop);
            return;
        }
        let mut roles = world.query::<&SimulationRole>().peekable();
        if roles.peek().is_none() {
            let participants = self
                .selected
                .into_iter()
                .map(|entity| (entity, StudioBodyMotion::Dynamic));
            self.simulation_request = Some(StudioPreviewAction::Start(participants.collect()));
            return;
        }
        let mut platform = None;
        let participants = roles
            .map(|(entity, role)| {
                let motion = match role {
                    SimulationRole::Dynamic => StudioBodyMotion::Dynamic,
                    SimulationRole::Static => StudioBodyMotion::Static,
                    SimulationRole::Lift => {
                        platform = Some(entity);
                        StudioBodyMotion::Static
                    }
                };
                (entity, motion)
            })
            .collect();
        if let Some(platform) = platform {
            self.lift_request = Some(StudioLiftRequest {
                participants,
                platform,
            });
        } else {
            self.simulation_request = Some(StudioPreviewAction::Start(participants));
        }
    }

    /// Shows panels and applies any validated edit before the caller collects the scene.
    pub fn show(
        &mut self,
        mut input: egui::RawInput,
        world: &mut World,
        objects: &[(Entity, String)],
        fps: Option<f64>,
        presented: Option<ViewportInput<'_>>,
    ) -> PanelFrame {
        self.add_sphere = false;
        self.add_capsule = false;
        let editing = !self.simulating;
        let cancel_inspector = !input.focused
            || input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            });
        let accepts_viewport_press = presented.is_some_and(|input| input.events.iter().any(|event| {
            matches!(event, StudioEvent::Primary(point, true) if inside_viewport(input.view.viewport, point))
        }));
        if editing && (cancel_inspector || accepts_viewport_press || self.files.close_requested) {
            inspector::finish(
                &mut self.inspector_draft,
                world,
                &mut self.history,
                cancel_inspector,
            );
        }
        if std::mem::take(&mut self.files.close_requested) {
            self.gizmo.cancel(world);
            self.files.handle_close(self.history.is_dirty());
        }
        let file_modal = self.files.busy();
        let presented = presented.filter(|_| !file_modal);
        let can_replay =
            editing && !file_modal && !self.gizmo.is_dragging() && self.inspector_draft.is_none();
        let queued = self.history_action.take();
        let replayed = can_replay
            && queued
                .or_else(|| history_controls::shortcut(&mut input, &self.context))
                .is_some_and(|action| self.replay(world, action));
        let refreshed = replayed.then(|| studio_outliner(world));
        let objects = refreshed.as_deref().unwrap_or(objects);
        self.selected = self.selected.filter(|&entity| {
            world.get::<Transform>(entity).is_some()
                && objects.iter().any(|(object, _)| *object == entity)
        });
        // Structural edits run once at the frame boundary, before egui visits the scene.
        let remaining;
        let removed = (editing && !replayed)
            .then(|| self.delete_selected(&input, presented, world))
            .flatten();
        let objects = if let Some(removed) = removed {
            remaining = objects
                .iter()
                .filter(|(entity, _)| *entity != removed)
                .cloned()
                .collect::<Vec<_>>();
            remaining.as_slice()
        } else {
            objects
        };
        if std::mem::take(&mut self.select_on_open) && self.selected.is_none() {
            self.selected = objects
                .iter()
                .map(|(entity, _)| *entity)
                .find(|&id| world.get::<Transform>(id).is_some());
        }
        let mut viewport = Rect::NOTHING;
        let mut toggle_grid = false;
        let mut add_prop = None;
        let mut simulation_clicked = false;
        let mut role_edit = None;
        let mut surface_edit = None;
        let mut capsule_edit = None;
        let mut mass_edit = None;
        let mut pending = None;
        if presented.is_none() {
            self.gizmo.cancel(world);
        }
        let mut viewport_owns_input = file_modal;
        let mut interaction = presented.filter(|_| editing && !replayed);
        let chrome = Frame::new()
            .fill(BAR)
            .inner_margin(Margin::symmetric(10, 5));
        let panel = Frame::new().fill(PANEL);
        let body = Frame::new().inner_margin(8);
        let output = self.context.run_ui(input, |ui| {
            if editing {
                self.files.show_dialog(ui.ctx(), self.history.is_dirty());
            }
            let size = ui.available_size();
            let Some(layout) = WorkspaceLayout::new([size.x.round() as u32, size.y.round() as u32])
            else {
                return;
            };
            if let Some(ViewportInput { view, .. }) = presented {
                let [x, y] = view.viewport.origin.map(|px| px as f32);
                let [width, height] = view.viewport.size.map(|px| px as f32);
                let scale = ui.ctx().pixels_per_point();
                let rect =
                    Rect::from_min_size(pos2(x / scale, y / scale), vec2(width, height) / scale);
                let response = ui.interact(rect, ui.scope_id().with("scene-pick"), Sense::CLICK);
                if let Some(input) = interaction.take() {
                    viewport_owns_input =
                        self.gizmo
                            .update(ui, world, self.selected, input, rect, &mut self.history);
                    if !viewport_owns_input
                        && input.click
                        && response.clicked_by(egui::PointerButton::Primary)
                        && let Some(point) = response.interact_pointer_pos()
                        && rect.contains(point)
                        && point.x < rect.right()
                        && point.y < rect.bottom()
                    {
                        self.viewport_focused = true;
                        ui.ctx().memory_mut(|memory| {
                            if let Some(id) = memory.focused() {
                                memory.surrender_focus(id);
                            }
                        });
                        self.selected = picking::pick(
                            view,
                            Vec2::new(point.x, point.y) * scale,
                            world,
                            objects,
                        );
                    }
                }
            }
            let sidebar_width = size.x.round() - layout.viewport.size[0] as f32;
            Panel::top("toolbar")
                .exact_size(TOP as f32)
                .frame(chrome)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(RichText::new("Studio").strong());
                        if self.history.is_dirty() {
                            ui.label(RichText::new("Modified").small().color(MUTED));
                        }
                        ui.separator();
                        self.files
                            .menu(ui, editing && !file_modal && !self.gizmo.is_dragging());
                        self.history_action = history_controls::menu(ui, &self.history, can_replay);
                        ui.menu_button("View", |ui| {
                            if ui.button("Toggle Grid    G").clicked() {
                                toggle_grid = true;
                                ui.close();
                            }
                            if ui
                                .checkbox(&mut self.show_colliders, "Show Colliders")
                                .changed()
                            {
                                ui.close();
                            }
                        });
                        ui.separator();
                        ui.add_enabled_ui(editing, |ui| {
                            for (label, prop) in [
                                ("Add Cube", StudioProp::Cube),
                                ("Add Wall", StudioProp::Wall),
                                ("Add Pillar", StudioProp::Pillar),
                            ] {
                                if ui.add_sized([80.0, 24.0], Button::new(label)).clicked() {
                                    add_prop = Some(prop);
                                }
                            }
                            if !self.files.demo_only {
                                self.add_sphere = ui
                                    .add_sized([80.0, 24.0], Button::new("Add Sphere"))
                                    .clicked();
                                self.add_capsule = ui
                                    .add_sized([80.0, 24.0], Button::new("Add Capsule"))
                                    .clicked();
                            }
                        });
                        ui.separator();
                        ui.add_enabled_ui(editing, |ui| self.gizmo.tools(ui, world));
                        ui.separator();
                        let (dynamic, fixed, lifts) = world.query::<&SimulationRole>().fold(
                            (0, 0, 0),
                            |(dynamic, fixed, lifts), (_, role)| match role {
                                SimulationRole::Dynamic => (dynamic + 1, fixed, lifts),
                                SimulationRole::Static => (dynamic, fixed + 1, lifts),
                                SimulationRole::Lift => (dynamic, fixed, lifts + 1),
                            },
                        );
                        let has_roles = dynamic + fixed + lifts != 0;
                        let group_problem = if lifts > 1 {
                            Some("Choose only one Lift")
                        } else if has_roles && dynamic == 0 {
                            Some("Add a Dynamic prop")
                        } else {
                            None
                        };
                        let (label, available) = if self.simulating {
                            ("Stop Simulation", Ok(()))
                        } else if !has_roles {
                            let selected = self
                                .selected
                                .ok_or(StudioSimulationUnavailable::UnsupportedSelection);
                            (
                                "Start Simulation",
                                selected
                                    .and_then(|entity| validate_studio_simulation(world, entity)),
                            )
                        } else {
                            ("Start Simulation", Ok(()))
                        };
                        if ui
                            .add_enabled(
                                self.simulating
                                    || (can_replay && group_problem.is_none() && available.is_ok()),
                                Button::new(label),
                            )
                            .on_disabled_hover_ui(|ui| {
                                if !can_replay {
                                    ui.label("Finish the current edit before starting simulation.");
                                } else if let Some(problem) = group_problem {
                                    ui.label(problem);
                                } else if let Err(reason) = available {
                                    ui.label(reason.to_string());
                                }
                            })
                            .clicked()
                        {
                            simulation_clicked = true;
                        }
                        if self.simulating {
                            if self.paused {
                                if ui.button("Resume Simulation").clicked() {
                                    self.preview_control = Some(StudioPreviewControl::Resume);
                                }
                                if ui.button("Step").clicked() {
                                    self.preview_control = Some(StudioPreviewControl::Step);
                                }
                            } else if ui.button("Pause Simulation").clicked() {
                                self.preview_control = Some(StudioPreviewControl::Pause);
                            }
                        }
                        if lifts > 0 {
                            ui.label(format!("{dynamic} dynamic · {fixed} static · {lifts} lift"));
                        } else if has_roles {
                            ui.label(format!("{dynamic} dynamic · {fixed} static"));
                        }
                        if let Some(problem) = group_problem {
                            ui.label(RichText::new(problem).small().color(MUTED));
                        }
                    });
                });
            Panel::right("sidebar")
                .exact_size(sidebar_width)
                .resizable(false)
                .frame(Frame::new().fill(PANEL))
                .show(ui, |ui| {
                    Panel::top("objects")
                        .exact_size(layout.outliner_height as f32)
                        .show_separator_line(true)
                        .frame(panel)
                        .show(ui, |ui| {
                            panel_heading(ui, "Scene Outliner");
                            body.show(ui, |ui| {
                                ui.add_enabled_ui(editing, |ui| {
                                    role_edit = show_outliner(
                                        ui,
                                        world,
                                        objects,
                                        &mut self.object_filter,
                                        &mut self.selected,
                                    );
                                });
                            });
                        });
                    egui::CentralPanel::no_frame().frame(panel).show(ui, |ui| {
                        panel_heading(ui, "Inspector");
                        ScrollArea::vertical().show(ui, |ui| {
                            body.show(ui, |ui| {
                                let Some(entity) = self.selected else {
                                    ui.label(
                                        RichText::new("Select an object to edit its transform.")
                                            .small()
                                            .color(MUTED),
                                    );
                                    return;
                                };
                                if let Some((_, name)) =
                                    objects.iter().find(|(object, _)| *object == entity)
                                {
                                    ui.label(RichText::new(name).size(15.0).strong());
                                }
                                if let Some(&transform) = world.get::<Transform>(entity) {
                                    ui.add_space(4.0);
                                    Frame::new()
                                        .fill(HEADER)
                                        .inner_margin(Margin::symmetric(7, 4))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.label(
                                                RichText::new("Local Transform").small().strong(),
                                            );
                                        });
                                    if let Some(frame) = ui
                                        .push_id(entity, |ui| {
                                            ui.add_enabled_ui(editing, |ui| {
                                                inspector::show(ui, &self.registry, transform)
                                            })
                                            .inner
                                        })
                                        .inner
                                    {
                                        pending = Some((entity, frame));
                                    }
                                    let dynamic = match world.get::<SimulationRole>(entity) {
                                        Some(role) => *role == SimulationRole::Dynamic,
                                        None => world.query::<&SimulationRole>().next().is_none(),
                                    };
                                    if studio_imported_bounds(world, entity).is_none() {
                                        if dynamic {
                                            let surface = world
                                                .get::<ScenePhysicsSurface>(entity)
                                                .copied()
                                                .unwrap_or_default();
                                            surface_edit = physics_preview::show(
                                                ui,
                                                entity,
                                                surface,
                                                editing && !file_modal && !replayed,
                                            )
                                            .map(|surface| (entity, surface));
                                        }
                                        if !self.files.demo_only
                                            && let Some(size) =
                                                StudioCapsuleSize::for_entity(world, entity)
                                        {
                                            let error = self
                                                .capsule_size_error
                                                .as_ref()
                                                .filter(|(owner, _)| *owner == entity)
                                                .map(|(_, message)| message.as_str());
                                            capsule_edit = physics_preview::capsule_dimensions(
                                                ui,
                                                entity,
                                                size,
                                                editing && !file_modal && !replayed,
                                                error,
                                            )
                                            .map(|result| (entity, result));
                                        }
                                        if world.get::<StudioSphere>(entity).is_none()
                                            && world.get::<StudioCapsule>(entity).is_none()
                                        {
                                            mass_edit = preview_mass::show(
                                                ui,
                                                entity,
                                                transform.scale,
                                                world.get::<ScenePhysicsMass>(entity).copied(),
                                                editing && !file_modal && !replayed,
                                            )
                                            .map(|mass| (entity, mass));
                                        }
                                    }
                                }
                            });
                        });
                    });
                });
            viewport = ui.available_rect_before_wrap();
            if let Some(ViewportInput { view, .. }) = presented {
                let painter = ui.painter().with_clip_rect(viewport);
                let scale = ui.ctx().pixels_per_point();
                if let Some((entity, model)) = self.selected.and_then(|entity| {
                    let model = if world.parent(entity).is_none() {
                        world
                            .get::<Transform>(entity)
                            .map(|transform| transform.to_matrix())
                    } else {
                        world
                            .get::<GlobalTransform>(entity)
                            .map(|transform| transform.0)
                    };
                    model.map(|model| (entity, model))
                }) {
                    for edge in picking::outline(view, model, picking::bounds(world, entity)) {
                        painter.line_segment(
                            edge.map(|point| pos2(point.x / scale, point.y / scale)),
                            Stroke::new(1.25, ACCENT),
                        );
                    }
                }
            }
            paint_viewport_badge(ui, viewport, Align2::LEFT_TOP, VIEWPORT_HINT.to_owned());
            paint_frame_status(ui, viewport, objects.len(), fps);
            if editing && let Some(ViewportInput { view, .. }) = presented {
                self.gizmo.paint(ui, viewport, view, world, self.selected);
            }
        });
        if !cancel_inspector && let Some((entity, result)) = capsule_edit {
            match result {
                Ok(size) => {
                    self.capsule_resize = Some((entity, size));
                    self.capsule_size_error = None;
                }
                Err(message) => self.capsule_size_error = Some((entity, message.into())),
            }
        }
        if !cancel_inspector
            && let Some((entity, surface)) = surface_edit
            && let Some(edit) = SceneEdit::physics_surface(world, entity, surface)
            && let Err(error) = self.history.execute(world, edit)
        {
            eprintln!("could not change the studio physics surface: {error}");
        }
        if !cancel_inspector
            && let Some((entity, mass)) = mass_edit
            && let Some(edit) = SceneEdit::physics_mass(world, entity, mass)
            && let Err(error) = self.history.execute(world, edit)
        {
            eprintln!("could not change the studio physics mass: {error}");
        }
        if let Some((entity, role)) = role_edit {
            if let Some(edit) = SceneEdit::physics_role(world, entity, role)
                && let Err(error) = self.history.execute(world, edit)
            {
                eprintln!("could not change the studio physics role: {error}");
            }
        } else if simulation_clicked {
            self.queue_simulation(world);
        }
        if editing && !cancel_inspector && !replayed {
            inspector::update(&mut self.inspector_draft, world, &mut self.history, pending);
        }
        if editing && self.files.busy() {
            inspector::finish(&mut self.inspector_draft, world, &mut self.history, false);
        }
        PanelFrame {
            output,
            viewport,
            toggle_grid,
            add_prop,
            viewport_owns_input,
        }
    }

    fn replay(&mut self, world: &mut World, action: history_controls::Action) -> bool {
        let redo = action == history_controls::Action::Redo;
        let target = self.history.replay_target(redo);
        let result = if redo {
            self.history.redo(world)
        } else {
            self.history.undo(world)
        };
        match result {
            Ok(true) => {
                self.selected = target.and_then(|target| target.resolve(world));
                self.outliner_refresh = true;
                true
            }
            Ok(false) => false,
            Err(error) => {
                eprintln!("could not replay studio edit: {error}");
                false
            }
        }
    }

    fn delete_selected(
        &mut self,
        input: &egui::RawInput,
        presented: Option<ViewportInput<'_>>,
        world: &mut World,
    ) -> Option<Entity> {
        if !input.focused || presented.is_none_or(changes_viewport_focus) {
            self.viewport_focused = false;
        }
        if !self.viewport_focused
            || self.gizmo.is_dragging()
            || self.context.egui_wants_keyboard_input()
            || egui::Popup::is_any_open(&self.context)
            || input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }))
            || !input.events.iter().any(is_delete_press)
        {
            return None;
        }
        let entity = self.selected?;
        let edit = SceneEdit::delete(world, entity)?;
        if self.history.execute(world, edit).is_ok() {
            self.selected = None;
            return Some(entity);
        }
        None
    }
}

fn changes_viewport_focus(input: ViewportInput<'_>) -> bool {
    let rect = input.view.viewport;
    input.events.iter().any(|event| match *event {
        StudioEvent::Primary(point, true) => !inside_viewport(rect, &point),
        StudioEvent::Key(StudioKey::Tab, true, _)
        | StudioEvent::CameraCapture
        | StudioEvent::PointerGone
        | StudioEvent::Focus(false) => true,
        _ => false,
    })
}

fn inside_viewport(rect: PixelRect, point: &[f32; 2]) -> bool {
    point.iter().enumerate().all(|(axis, value)| {
        let start = rect.origin[axis] as f32;
        (start..start + rect.size[axis] as f32).contains(value)
    })
}

fn is_delete_press(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key {
        key: egui::Key::Delete | egui::Key::Backspace,
        pressed: true,
        repeat: false,
        modifiers,
        ..
    } if modifiers.is_none())
}

fn panel_heading(ui: &mut egui::Ui, label: &'static str) {
    Panel::top(label)
        .exact_size(28.0)
        .show_separator_line(true)
        .frame(
            Frame::new()
                .fill(BAR)
                .inner_margin(Margin::symmetric(10, 5)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(label).size(12.0).strong());
            });
        });
}

fn simulation_options(
    ui: &mut egui::Ui,
    role: &mut Option<SimulationRole>,
    imported: bool,
    dynamic_available: bool,
    static_available: bool,
) {
    ui.selectable_value(role, None, "Off");
    if !imported {
        ui.add_enabled_ui(dynamic_available, |ui| {
            ui.selectable_value(role, Some(SimulationRole::Dynamic), "Dynamic");
        });
    }
    ui.add_enabled_ui(static_available, |ui| {
        ui.selectable_value(role, Some(SimulationRole::Static), "Static");
        if !imported {
            ui.selectable_value(role, Some(SimulationRole::Lift), "Lift");
        }
    });
}

fn show_outliner(
    ui: &mut egui::Ui,
    world: &World,
    objects: &[(Entity, String)],
    filter: &mut String,
    selection: &mut Option<Entity>,
) -> Option<(Entity, Option<SimulationRole>)> {
    let mut change = None;
    let width = ui.available_width();
    ui.add_sized(
        [width, 24.0],
        TextEdit::singleline(filter)
            .desired_width(width)
            .hint_text("Search objects...")
            .id_salt("object-search"),
    );
    Frame::new()
        .fill(HEADER)
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 17.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.label(RichText::new("Simulate").small().color(MUTED));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(RichText::new("Name").small().color(MUTED));
                    });
                },
            );
        });
    let filter = filter.trim().as_bytes();
    ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut has_match = false;
        for (entity, label) in objects {
            if !filter.is_empty()
                && !label
                    .as_bytes()
                    .windows(filter.len())
                    .any(|part| part.eq_ignore_ascii_case(filter))
            {
                continue;
            }
            has_match = true;
            let selected = *selection == Some(*entity);
            ui.push_id(*entity, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 23.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let old_role = world.get::<SimulationRole>(*entity).copied();
                        let mut role = old_role;
                        let static_status =
                            validate_studio_collider(world, *entity, StudioColliderRole::Static);
                        let dynamic_available = validate_studio_simulation(world, *entity).is_ok();
                        let can_choose_role =
                            static_status.is_ok() || dynamic_available || role.is_some();
                        ui.add_enabled_ui(can_choose_role, |ui| {
                            egui::ComboBox::from_id_salt("simulation-role")
                                .width(68.0)
                                .selected_text(match role {
                                    None => "Off",
                                    Some(SimulationRole::Dynamic) => "Dynamic",
                                    Some(SimulationRole::Static) => "Static",
                                    Some(SimulationRole::Lift) => "Lift",
                                })
                                .show_ui(ui, |ui| {
                                    let imported = studio_imported_bounds(world, *entity).is_some();
                                    simulation_options(
                                        ui,
                                        &mut role,
                                        imported,
                                        dynamic_available,
                                        static_status.is_ok(),
                                    );
                                });
                        })
                        .response
                        .on_disabled_hover_ui(|ui| {
                            if let Err(reason) = static_status {
                                ui.label(reason.to_string());
                            }
                        });
                        if role != old_role {
                            change = Some((*entity, role));
                        }
                        if object_row(ui, label, selected).clicked() {
                            *selection = Some(*entity);
                        }
                    },
                );
            });
        }
        if !has_match {
            let message = if objects.is_empty() {
                "No objects"
            } else {
                "No matching objects"
            };
            ui.label(RichText::new(message).small().color(MUTED));
        }
    });
    change
}

const VIEWPORT_HINT: &str = "Perspective   ·   G: Grid";

fn paint_viewport_badge(ui: &egui::Ui, viewport: Rect, align: Align2, text: String) {
    let painter = ui.painter().with_clip_rect(viewport);
    let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), TEXT);
    let padding = vec2(8.0, 4.0);
    let available = viewport.shrink(10.0);
    let background = align.align_size_within_rect(galley.size() + padding * 2.0, available);
    if available.contains_rect(background) {
        painter.rect(
            background,
            2,
            BAR,
            Stroke::new(1.0, BORDER),
            StrokeKind::Inside,
        );
        painter.galley(background.min + padding, galley, TEXT);
    }
}

fn paint_frame_status(ui: &egui::Ui, viewport: Rect, count: usize, fps: Option<f64>) {
    let noun = if count == 1 { "object" } else { "objects" };
    let sample = fps.filter(|value| value.is_finite() && *value > 0.0);
    let status = sample.map_or_else(
        || format!("FPS —   Frame —   {count} {noun}"),
        |fps| {
            format!(
                "FPS {fps:.0}   Frame {:.2} ms   {count} {noun}",
                1000.0 / fps
            )
        },
    );
    paint_viewport_badge(ui, viewport, Align2::RIGHT_BOTTOM, status);
}

fn object_row(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::click());
    row.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), selected, label));
    let painter = ui.painter().with_clip_rect(rect);
    if selected {
        painter.rect_filled(rect, 2, SELECTED);
        let marker = Rect::from_min_max(
            pos2(rect.left() + 1.0, rect.top() + 4.0),
            pos2(rect.left() + 3.0, rect.bottom() - 4.0),
        );
        painter.rect_filled(marker, 1, TEXT);
    } else if row.hovered() {
        painter.rect_filled(rect, 2, ui.visuals().widgets.hovered.bg_fill);
    }
    if row.has_focus() {
        painter.rect_stroke(rect, 2, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
    }
    painter.text(
        rect.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        TEXT,
    );
    row.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn themed_context() -> egui::Context {
    let context = egui::Context::default();
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "Roboto".into(),
        std::sync::Arc::new(FontData::from_static(include_bytes!(
            "../../assets/Roboto-Regular.ttf"
        ))),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("Roboto".into());
    }
    context.set_fonts(fonts);
    context.set_theme(egui::Theme::Dark);
    context.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = vec2(5.0, 4.0);
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.extreme_bg_color = FIELD;
        style.visuals.panel_fill = PANEL;
        style.visuals.widgets.noninteractive.bg_stroke.color = BORDER;
        style.visuals.selection.bg_fill = SELECTED;
        style.visuals.selection.stroke.color = ACCENT;
        style.visuals.widgets.inactive.bg_fill = HEADER;
        style.visuals.widgets.hovered.bg_fill = HOVER;
        style.visuals.widgets.active.bg_fill = HEADER;
        style.visuals.widgets.inactive.weak_bg_fill = HEADER;
        style.visuals.widgets.hovered.weak_bg_fill = HOVER;
        style.visuals.widgets.active.weak_bg_fill = HEADER;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER);
        style.visuals.widgets.active.bg_stroke.color = ACCENT;
        for widget in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            widget.corner_radius = 2.into();
        }
    });
    context.options_mut(|options| options.zoom_with_keyboard = false);
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restitution_field_rejects_invalid_text_and_locks_during_preview() {
        check_coefficient_field("Restitution", 0.0, 0.6, |surface| surface.restitution());
    }

    #[test]
    fn friction_field_rejects_invalid_text_and_locks_during_preview() {
        check_coefficient_field("Friction", 0.5, 0.8, |surface| surface.friction());
    }

    fn check_coefficient_field(
        field: &str,
        default: f32,
        chosen: f32,
        coefficient: impl Fn(mythraan_scene::ScenePhysicsSurface) -> f32,
    ) {
        use mythraan_runtime::{
            STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
        };
        use mythraan_scene::{SceneDocument, SceneObject, ScenePhysicsSurface};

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
        let rows = studio_outliner(&world);
        let cube = rows[0].0;
        let mut editor = EditorPanels::new().unwrap();
        editor.select(cube);

        let draw = |editor: &mut EditorPanels, world: &mut World, events| {
            editor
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
        let enter = |editor: &mut EditorPanels,
                     world: &mut World,
                     field: &str,
                     shown: &str,
                     typed: &str| {
            let output = draw(editor, world, vec![]);
            let label = find_text(&output.shapes, |text, _| text == field);
            let value = label.and_then(|label| {
                find_text(&output.shapes, |text, point| {
                    text == shown && (point.y - label.y).abs() < 8.0
                })
            });
            output.drop_without_applying_deltas();
            let button = value.unwrap_or_else(|| panic!("missing {field} value {shown}"));
            for pressed in [true, false] {
                draw(
                    editor,
                    world,
                    vec![
                        egui::Event::PointerMoved(button),
                        egui::Event::PointerButton {
                            pos: button,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                )
                .drop_without_applying_deltas();
            }
            draw(editor, world, vec![egui::Event::Text(typed.into())])
                .drop_without_applying_deltas();
            draw(
                editor,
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
        let surface = |world: &World| {
            world
                .get::<ScenePhysicsSurface>(cube)
                .copied()
                .unwrap_or_default()
        };
        assert_eq!(coefficient(surface(&world)), default);
        let (other, other_text) = if field == "Friction" {
            ("Restitution", "0.00")
        } else {
            ("Friction", "0.50")
        };
        let other_value = |world: &World| {
            if other == "Friction" {
                surface(world).friction()
            } else {
                surface(world).restitution()
            }
        };
        enter(&mut editor, &mut world, other, other_text, "0.35");
        assert_eq!(other_value(&world), 0.35);
        editor.history.mark_saved();
        let default_text = format!("{default:.2}");
        let chosen_text = format!("{chosen:.2}");
        enter(&mut editor, &mut world, field, &default_text, &chosen_text);
        assert_eq!(coefficient(surface(&world)), chosen);
        assert_eq!(other_value(&world), 0.35);
        assert!(editor.history.is_dirty());
        assert!(editor.history.undo(&mut world).unwrap());
        assert_eq!(coefficient(surface(&world)), default);
        assert!(!editor.history.is_dirty());
        assert!(editor.history.redo(&mut world).unwrap());
        assert_eq!(coefficient(surface(&world)), chosen);
        editor.history.mark_saved();
        for invalid in ["1.25", "NaN", "-0.1"] {
            enter(&mut editor, &mut world, field, &chosen_text, invalid);
            assert_eq!(coefficient(surface(&world)), chosen);
            assert!(!editor.history.is_dirty());
        }

        editor.simulating = true;
        for paused in [false, true] {
            editor.paused = paused;
            enter(&mut editor, &mut world, field, &chosen_text, "0.2");
            assert_eq!(coefficient(surface(&world)), chosen);
        }
        editor.simulating = false;
        editor.paused = false;
        assert_eq!(coefficient(surface(&world)), chosen);
        assert!(!editor.history.is_dirty());

        world.insert(cube, SimulationRole::Static).unwrap();
        let output = draw(&mut editor, &mut world, vec![]);
        let label = find_text(&output.shapes, |text, _| text == field);
        output.drop_without_applying_deltas();
        assert!(label.is_none());
        assert_eq!(coefficient(surface(&world)), chosen);
        editor.scene_replaced();
        let (replacement, _) = studio_world_from_document(&document).unwrap();
        assert_eq!(studio_outliner(&replacement)[0].0, cube);
        assert_eq!(coefficient(surface(&replacement)), default);
    }

    #[test]
    fn restored_physics_roles_drive_the_outliner_and_start_without_reassignment() {
        use mythraan_math::glam::Vec3;
        use mythraan_runtime::{
            STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
        };
        use mythraan_scene::{SceneDocument, SceneObject, ScenePhysicsRole};

        let objects =
            [(9, "Platform", 1.0), (4, "Falling Cube", 3.0)].map(|(id, name, y)| SceneObject {
                id,
                name: name.into(),
                transform: Transform {
                    translation: Vec3::Y * y,
                    ..Transform::IDENTITY
                }
                .into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            });
        let document = SceneDocument::new(10, objects.into())
            .unwrap()
            .with_physics_roles([
                (9, ScenePhysicsRole::Static),
                (4, ScenePhysicsRole::Dynamic),
            ])
            .unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let rows = studio_outliner(&world);
        let mut editor = EditorPanels::new().unwrap();
        editor.scene_replaced();
        let draw = |editor: &mut EditorPanels, world: &mut World, events| {
            editor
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
        let output = draw(&mut editor, &mut world, vec![]);
        let start = find_text(&output.shapes, |text, _| text == "Start Simulation").unwrap();
        let has_roles =
            find_text(&output.shapes, |text, _| text == "1 dynamic · 1 static").is_some();
        output.drop_without_applying_deltas();
        assert!(has_roles);
        assert_eq!(editor.authored_colliders(&world).len(), 2);
        assert_eq!(editor.selected, None);
        for pressed in [true, false] {
            draw(
                &mut editor,
                &mut world,
                vec![
                    egui::Event::PointerMoved(start),
                    egui::Event::PointerButton {
                        pos: start,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        let Some(StudioPreviewAction::Start(participants)) = editor.simulation_request.take()
        else {
            panic!("expected a group request");
        };
        assert_eq!(participants.len(), 2);
        assert!(participants.contains(&(rows[0].0, StudioBodyMotion::Static)));
        assert!(participants.contains(&(rows[1].0, StudioBodyMotion::Dynamic)));
        assert!(!editor.history.is_dirty());
    }

    #[test]
    fn paused_toolbar_queues_controls_without_changing_the_displayed_state() {
        let mut editor = EditorPanels::new().unwrap();
        let mut world = World::new();
        let show = |editor: &mut EditorPanels, world: &mut World, events| {
            editor
                .show(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    world,
                    &[],
                    None,
                    None,
                )
                .output
        };
        let output = show(&mut editor, &mut world, vec![]);
        let idle_has_controls = find_text(&output.shapes, |text, _| {
            matches!(text, "Pause Simulation" | "Resume Simulation" | "Step")
        })
        .is_some();
        output.drop_without_applying_deltas();
        assert!(!idle_has_controls);

        editor.simulating = true;
        for (paused, label, command) in [
            (false, "Pause Simulation", StudioPreviewControl::Pause),
            (true, "Step", StudioPreviewControl::Step),
            (true, "Resume Simulation", StudioPreviewControl::Resume),
        ] {
            editor.paused = paused;
            let output = show(&mut editor, &mut world, vec![]);
            let button = find_text(&output.shapes, |text, _| text == label);
            let stop = find_text(&output.shapes, |text, _| text == "Stop Simulation");
            let step = find_text(&output.shapes, |text, _| text == "Step");
            output.drop_without_applying_deltas();
            assert_eq!(step.is_some(), paused);
            assert!(stop.is_some());
            let button = button.unwrap_or_else(|| panic!("missing {label}"));
            for pressed in [true, false] {
                show(
                    &mut editor,
                    &mut world,
                    vec![
                        egui::Event::PointerMoved(button),
                        egui::Event::PointerButton {
                            pos: button,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                )
                .drop_without_applying_deltas();
            }
            assert_eq!(editor.preview_control.take(), Some(command));
            assert_eq!(editor.paused, paused);
        }
    }

    #[test]
    fn imported_collider_menu_offers_only_off_and_static() {
        let mut role = None;
        let context = themed_context();
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            simulation_options(ui, &mut role, true, false, true);
        });
        output.textures_delta.clear();
        for label in ["Off", "Static"] {
            assert!(find_text(&output.shapes, |text, _| text == label).is_some());
        }
        for label in ["Dynamic", "Lift"] {
            assert!(find_text(&output.shapes, |text, _| text == label).is_none());
        }
        assert!(role.is_none());
    }

    #[test]
    fn view_menu_toggles_collider_diagnostics_during_simulation() {
        let mut editor = EditorPanels::new().unwrap();
        let mut world = World::new();
        let show = |editor: &mut EditorPanels, world: &mut World, events| {
            editor
                .show(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    world,
                    &[],
                    None,
                    None,
                )
                .output
        };
        let click = |editor: &mut EditorPanels, world: &mut World, position| {
            for pressed in [true, false] {
                show(
                    editor,
                    world,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                )
                .drop_without_applying_deltas();
            }
        };
        assert!(!editor.show_colliders());
        for (simulating, enabled) in [(false, true), (true, false), (true, true)] {
            editor.simulating = simulating;
            let frame = show(&mut editor, &mut world, vec![]);
            let view = find_text(&frame.shapes, |text, _| text == "View").unwrap();
            frame.drop_without_applying_deltas();
            click(&mut editor, &mut world, view);
            let frame = show(&mut editor, &mut world, vec![]);
            let toggle = find_text(&frame.shapes, |text, _| text == "Show Colliders").unwrap();
            frame.drop_without_applying_deltas();
            click(&mut editor, &mut world, toggle);
            assert_eq!(editor.show_colliders(), enabled);
            assert!(editor.simulation_request.is_none());
            assert!(editor.lift_request.is_none());
            assert!(!editor.history.is_dirty());
        }
    }

    #[test]
    fn collider_overlay_is_opt_in_and_uses_the_authored_preview_group() {
        use mythraan_math::glam::Vec3;
        use mythraan_runtime::{
            STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
        };
        use mythraan_scene::{SceneDocument, SceneObject};

        let props = ["Platform", "Wall"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| SceneObject {
                id: index as u64 + 1,
                name: name.into(),
                transform: Transform {
                    translation: Vec3::new(index as f32 * 2.0, 1.0, 0.0),
                    ..Transform::IDENTITY
                }
                .into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            })
            .collect();
        let document = SceneDocument::new(3, props).unwrap();
        let (mut world, _) = studio_world_from_document(&document).unwrap();
        let objects = studio_outliner(&world);
        let (lift, wall) = (objects[0].0, objects[1].0);
        let mut editor = EditorPanels::new().unwrap();
        assert!(!editor.show_colliders());
        editor.select(wall);
        assert_eq!(editor.authored_colliders(&world)[0].entity, wall);
        assert_eq!(
            editor.authored_colliders(&world)[0].role,
            StudioColliderRole::Dynamic
        );
        world.insert(lift, SimulationRole::Lift).unwrap();
        let colliders = editor.authored_colliders(&world);
        assert_eq!(colliders.len(), 1);
        assert_eq!(colliders[0].entity, lift);
        assert_eq!(colliders[0].role, StudioColliderRole::Lift);

        editor.show_colliders = true;
        (world, _) = studio_world_from_document(&document).unwrap();
        editor.scene_replaced();
        assert!(editor.show_colliders());
        assert!(editor.authored_colliders(&world).is_empty());
        assert!(!editor.history.is_dirty());
    }

    #[test]
    fn scene_replacement_clears_selection_even_if_the_new_world_reuses_the_handle() {
        let old = World::new().spawn().unwrap();
        let mut world = World::new();
        let replacement = world.spawn().unwrap();
        assert_eq!(old, replacement);
        world.insert(replacement, Transform::IDENTITY).unwrap();

        let mut editor = EditorPanels::new().unwrap();
        editor.select(old);
        editor.viewport_focused = true;
        editor.scene_replaced();
        let frame = editor.show(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 540.0),
                )),
                ..Default::default()
            },
            &mut world,
            &[(replacement, "New prop".to_owned())],
            None,
            None,
        );
        frame.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, None);
        assert!(!editor.viewport_focused);
        assert_eq!(
            world.get::<Transform>(replacement),
            Some(&Transform::IDENTITY)
        );
    }

    #[test]
    fn delete_shortcut_matches_only_unmodified_first_presses() {
        for key in [egui::Key::Delete, egui::Key::Backspace] {
            let event = |pressed, repeat, modifiers| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers,
            };
            assert!(is_delete_press(&event(true, false, egui::Modifiers::NONE)));
            assert!(!is_delete_press(&event(true, true, egui::Modifiers::NONE)));
            assert!(!is_delete_press(&event(
                false,
                false,
                egui::Modifiers::NONE
            )));
            assert!(!is_delete_press(&event(true, false, egui::Modifiers::ALT)));
        }
    }

    #[test]
    fn outside_click_camera_capture_tab_and_blur_clear_delete_focus() {
        use mythraan_math::{
            camera::Camera,
            glam::{Mat4, Vec3},
        };
        use mythraan_runtime::PixelRect;

        let view = StudioView {
            camera: Camera::looking_at(Vec3::Z, Vec3::ZERO, 1.0).unwrap(),
            projection: Mat4::IDENTITY,
            viewport: PixelRect {
                origin: [0, 36],
                size: [1100, 864],
            },
        };
        let changes = |events: &[StudioEvent]| {
            changes_viewport_focus(ViewportInput {
                view,
                click: false,
                events,
            })
        };
        let acquire = [StudioEvent::Primary([1099.0, 36.0], true)];
        assert!(!changes(&acquire));
        let release = [StudioEvent::Primary([1100.0, 50.0], false)];
        assert!(!changes(&release));
        for events in [
            [StudioEvent::Primary([1100.0, 50.0], true)],
            [StudioEvent::Focus(false)],
            [StudioEvent::PointerGone],
            [StudioEvent::CameraCapture],
            [StudioEvent::Key(StudioKey::Tab, true, false)],
        ] {
            assert!(changes(&events));
        }
    }

    pub(super) fn find_text(
        shapes: &[egui::epaint::ClippedShape],
        matches: impl Fn(&str, egui::Pos2) -> bool,
    ) -> Option<egui::Pos2> {
        fn visit(
            shape: &egui::Shape,
            matches: &impl Fn(&str, egui::Pos2) -> bool,
        ) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if matches(text.galley.text(), text.pos) => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| visit(shape, matches)),
                _ => None,
            }
        }
        shapes
            .iter()
            .find_map(|shape| visit(&shape.shape, &matches))
    }

    #[test]
    fn simulation_toolbar_handles_a_tilted_wall_and_explains_floor_overlap() {
        use mythraan_math::glam::{Quat, Vec3};
        use mythraan_runtime::{
            STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
        };
        use mythraan_scene::{SceneDocument, SceneObject};

        let authored = Transform {
            translation: Vec3::Y * 2.0,
            rotation: Quat::from_rotation_z(0.35),
            scale: Vec3::new(1.8, 1.4, 0.3),
        };
        let scene = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Wall".to_owned(),
                transform: authored.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&scene).unwrap();
        let objects = studio_outliner(&world);
        let wall = objects[0].0;
        let mut editor = EditorPanels::new().unwrap();
        editor.select(wall);
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
            events,
            ..Default::default()
        };

        for (running, label, expected) in [
            (
                false,
                "Start Simulation",
                StudioPreviewAction::Start(vec![(wall, StudioBodyMotion::Dynamic)]),
            ),
            (true, "Stop Simulation", StudioPreviewAction::Stop),
        ] {
            editor.simulating = running;
            let output = editor
                .show(input(vec![]), &mut world, &objects, None, None)
                .output;
            let button = find_text(&output.shapes, |text, _| text == label).unwrap();
            output.drop_without_applying_deltas();
            for pressed in [true, false] {
                editor
                    .show(
                        input(vec![
                            egui::Event::PointerMoved(button),
                            egui::Event::PointerButton {
                                pos: button,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]),
                        &mut world,
                        &objects,
                        None,
                        None,
                    )
                    .output
                    .drop_without_applying_deltas();
            }
            assert_eq!(editor.simulation_request.take(), Some(expected));
            assert_eq!(editor.selected, Some(wall));
            assert_eq!(world.get::<Transform>(wall), Some(&authored));
        }

        editor.simulating = false;
        world.get_mut::<Transform>(wall).unwrap().translation.y = 0.0;
        let output = editor
            .show(input(vec![]), &mut world, &objects, None, None)
            .output;
        let button = find_text(&output.shapes, |text, _| text == "Start Simulation").unwrap();
        output.drop_without_applying_deltas();

        let mut hover = input(vec![egui::Event::PointerMoved(button)]);
        hover.time = Some(1.0);
        editor
            .show(hover, &mut world, &objects, None, None)
            .output
            .drop_without_applying_deltas();
        let mut showed_reason = false;
        for time in [1.1, 1.4, 1.7, 2.0] {
            let mut idle = input(vec![]);
            idle.time = Some(time);
            let output = editor.show(idle, &mut world, &objects, None, None).output;
            showed_reason |= find_text(&output.shapes, |text, _| {
                text.contains("intersects the floor")
            })
            .is_some();
            output.drop_without_applying_deltas();
        }
        assert!(showed_reason);
        for pressed in [true, false] {
            editor
                .show(
                    input(vec![egui::Event::PointerButton {
                        pos: button,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }]),
                    &mut world,
                    &objects,
                    None,
                    None,
                )
                .output
                .drop_without_applying_deltas();
        }
        assert_eq!(editor.simulation_request.take(), None);
    }

    #[test]
    fn outliner_keeps_authored_roles_during_preview_and_uses_the_replacement_world() {
        use mythraan_math::glam::Vec3;
        use mythraan_runtime::{
            STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_world_from_document,
        };
        use mythraan_scene::{SceneDocument, SceneObject};

        let objects = ["Base Box", "Upper Box", "Observer"];
        let authored = SceneDocument::new(
            4,
            objects
                .iter()
                .enumerate()
                .map(|(index, name)| SceneObject {
                    id: index as u64 + 1,
                    name: (*name).into(),
                    transform: Transform {
                        translation: Vec3::new(index as f32 * 2.0, 1.0, 0.0),
                        ..Transform::IDENTITY
                    }
                    .into(),
                    mesh: STUDIO_CUBE_MESH_ID,
                    material: STUDIO_NEUTRAL_MATERIAL_ID,
                })
                .collect(),
        )
        .unwrap();
        let (mut world, _) = studio_world_from_document(&authored).unwrap();
        let objects = studio_outliner(&world);
        let (base, upper, observer) = (objects[0].0, objects[1].0, objects[2].0);
        let mut editor = EditorPanels::new().unwrap();
        editor.select(observer);

        let show = |editor: &mut EditorPanels, world: &mut World, events| {
            editor
                .show(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    world,
                    &objects,
                    None,
                    None,
                )
                .output
        };
        let click = |editor: &mut EditorPanels, world: &mut World, position| {
            for pressed in [true, false] {
                show(
                    editor,
                    world,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                )
                .drop_without_applying_deltas();
            }
        };
        let find = |output: &egui::FullOutput, label| {
            find_text(&output.shapes, |text, _| text == label).unwrap()
        };
        let initial = show(&mut editor, &mut world, vec![]);
        let role_control = |label| pos2(1390.0, find(&initial, label).y);
        let base_role = role_control("Base Box");
        let upper_role = role_control("Upper Box");
        initial.drop_without_applying_deltas();
        let click_start = |editor: &mut EditorPanels, world: &mut World| {
            let current = show(editor, world, vec![]);
            let start = find(&current, "Start Simulation");
            current.drop_without_applying_deltas();
            click(editor, world, start);
        };

        let choose = |editor: &mut EditorPanels, world: &mut World, control, label| {
            click(editor, world, control);
            let popup = show(editor, world, vec![]);
            let option = popup
                .shapes
                .iter()
                .rev()
                .find_map(|shape| find_text(std::slice::from_ref(shape), |text, _| text == label))
                .unwrap();
            popup.drop_without_applying_deltas();
            click(editor, world, option);
        };
        choose(&mut editor, &mut world, base_role, "Static");
        click_start(&mut editor, &mut world);
        assert!(editor.simulation_request.take().is_none());
        let blocked = show(&mut editor, &mut world, vec![]);
        assert!(find_text(&blocked.shapes, |text, _| text == "Add a Dynamic prop").is_some());
        blocked.drop_without_applying_deltas();

        choose(&mut editor, &mut world, upper_role, "Dynamic");
        let configured = show(&mut editor, &mut world, vec![]);
        assert!(find_text(&configured.shapes, |text, _| text == "1 dynamic · 1 static").is_some());
        configured.drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(observer));
        assert!(editor.history.is_dirty());
        editor.history.mark_saved();
        let request = StudioPreviewAction::Start(vec![
            (base, StudioBodyMotion::Static),
            (upper, StudioBodyMotion::Dynamic),
        ]);
        click_start(&mut editor, &mut world);
        assert_eq!(editor.simulation_request.take(), Some(request.clone()));

        editor.simulating = true;
        click(&mut editor, &mut world, base_role);
        let running = show(&mut editor, &mut world, vec![]);
        let stop = find(&running, "Stop Simulation");
        running.drop_without_applying_deltas();
        click(&mut editor, &mut world, stop);
        assert_eq!(
            editor.simulation_request.take(),
            Some(StudioPreviewAction::Stop)
        );
        editor.simulating = false;
        click_start(&mut editor, &mut world);
        assert_eq!(editor.simulation_request.take(), Some(request));

        choose(&mut editor, &mut world, base_role, "Off");
        click_start(&mut editor, &mut world);
        assert_eq!(
            editor.simulation_request.take(),
            Some(StudioPreviewAction::Start(vec![(
                upper,
                StudioBodyMotion::Dynamic
            )]))
        );
        (world, _) = studio_world_from_document(&authored).unwrap();
        editor.scene_replaced();
        editor.select(observer);
        click_start(&mut editor, &mut world);
        assert_eq!(
            editor.simulation_request.take(),
            Some(StudioPreviewAction::Start(vec![(
                observer,
                StudioBodyMotion::Dynamic
            )]))
        );
        assert!(!editor.history.is_dirty());

        choose(&mut editor, &mut world, base_role, "Lift");
        click_start(&mut editor, &mut world);
        let blocked = show(&mut editor, &mut world, vec![]);
        assert!(find_text(&blocked.shapes, |text, _| text == "Add a Dynamic prop").is_some());
        blocked.drop_without_applying_deltas();
        assert!(editor.lift_request.is_none());
        assert!(editor.simulation_request.is_none());

        choose(&mut editor, &mut world, upper_role, "Lift");
        click_start(&mut editor, &mut world);
        let blocked = show(&mut editor, &mut world, vec![]);
        assert!(find_text(&blocked.shapes, |text, _| text == "Choose only one Lift").is_some());
        blocked.drop_without_applying_deltas();
        assert!(editor.lift_request.is_none());
        assert!(editor.simulation_request.is_none());

        choose(&mut editor, &mut world, upper_role, "Dynamic");
        let configured = show(&mut editor, &mut world, vec![]);
        assert!(
            find_text(&configured.shapes, |text, _| text
                == "1 dynamic · 0 static · 1 lift")
            .is_some()
        );
        configured.drop_without_applying_deltas();
        let request = StudioLiftRequest {
            platform: base,
            participants: vec![
                (base, StudioBodyMotion::Static),
                (upper, StudioBodyMotion::Dynamic),
            ],
        };
        click_start(&mut editor, &mut world);
        assert_eq!(editor.lift_request.take(), Some(request.clone()));
        assert!(editor.simulation_request.is_none());

        editor.simulating = true;
        let running = show(&mut editor, &mut world, vec![]);
        let stop = find_text(&running.shapes, |text, _| text == "Stop Simulation").unwrap();
        running.drop_without_applying_deltas();
        click(&mut editor, &mut world, stop);
        assert_eq!(
            editor.simulation_request.take(),
            Some(StudioPreviewAction::Stop)
        );
        editor.simulating = false;
        click_start(&mut editor, &mut world);
        assert_eq!(editor.lift_request.take(), Some(request));
        assert!(editor.history.is_dirty());

        (world, _) = studio_world_from_document(&authored).unwrap();
        editor.scene_replaced();
        editor.select(upper);
        click_start(&mut editor, &mut world);
        assert_eq!(
            editor.simulation_request.take(),
            Some(StudioPreviewAction::Start(vec![(
                upper,
                StudioBodyMotion::Dynamic
            )]))
        );
        assert!(editor.lift_request.is_none());
    }

    #[test]
    fn reference_workspace_shows_unclipped_panels_and_a_viewport_status() {
        const STATUS: &str = "FPS 60   Frame 16.67 ms   1 object";

        fn check(shape: &egui::Shape, clip: Rect, viewport: Rect) {
            match shape {
                egui::Shape::Text(text) if !text.galley.text().is_empty() => {
                    let bounds = text.visual_bounding_rect();
                    assert!(!text.galley.elided, "elided label: {}", text.galley.text());
                    assert!(
                        clip.expand(0.5).contains_rect(bounds),
                        "clipped label: {} at {bounds:?}, clip: {clip:?}",
                        text.galley.text(),
                    );
                    if text.galley.text() == STATUS {
                        assert!(viewport.contains_rect(bounds));
                        assert!(viewport.right() - bounds.right() < 24.0);
                        assert!(viewport.bottom() - bounds.bottom() < 24.0);
                    } else if text.galley.text() == VIEWPORT_HINT {
                        assert!(viewport.contains_rect(bounds));
                        assert!(bounds.left() - viewport.left() < 24.0);
                        assert!(bounds.top() - viewport.top() < 24.0);
                    } else {
                        assert!(
                            !viewport.intersects(bounds),
                            "panel label inside viewport: {}",
                            text.galley.text()
                        );
                    }
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        check(shape, clip, viewport);
                    }
                }
                _ => {}
            }
        }

        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        let mut editor = EditorPanels::new().unwrap();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))),
            ..Default::default()
        };
        let frame = editor.show(
            input,
            &mut world,
            &[(entity, "Platform".to_owned())],
            Some(60.0),
            None,
        );
        let viewport = frame.viewport;
        let mut output = frame.output;
        // Keep the texture delta from panicking on drop if a layout assertion fails.
        output.textures_delta.clear();
        assert_eq!(
            mythraan_runtime::PixelRect::from_points(
                [viewport.left(), viewport.top()],
                [viewport.right(), viewport.bottom()],
                1.0,
                [1440, 900],
            ),
            Some(mythraan_runtime::PixelRect {
                origin: [0, 36],
                size: [1100, 864],
            })
        );
        for text in [
            "Studio",
            "View",
            "Add Cube",
            "Add Wall",
            "Add Pillar",
            "Move",
            "Rotate",
            "Scene Outliner",
            "Search objects...",
            "Name",
            "Platform",
            "Inspector",
            "Local Transform",
            "Position · m",
            "Rotation · °",
            "Scale",
            VIEWPORT_HINT,
            STATUS,
        ] {
            assert!(
                find_text(&output.shapes, |label, _| label == text).is_some(),
                "missing label: {text}"
            );
        }
        let text_position = |label| find_text(&output.shapes, |text, _| text == label).unwrap();
        let outliner = text_position("Scene Outliner");
        let inspector = text_position("Inspector");
        assert!(outliner.x > viewport.right() && inspector.x > viewport.right());
        assert!(outliner.y < 324.0 && inspector.y > 324.0);
        let first_field = |label| {
            let label = find_text(&output.shapes, |text, pos| {
                text == label && pos.x > viewport.right()
            })
            .unwrap();
            find_text(&output.shapes, |text, pos| {
                (text == "0.000" || text == "1.000")
                    && pos.x > label.x
                    && (pos.y - label.y).abs() < 9.0
            })
            .unwrap()
        };
        let position = first_field("Position · m");
        for label in ["Rotation · °", "Scale"] {
            assert!((first_field(label).x - position.x).abs() <= 1.0);
        }
        for shape in &output.shapes {
            check(&shape.shape, shape.clip_rect, viewport);
        }
    }

    #[test]
    fn outliner_search_filters_names_and_keeps_the_selected_inspector() {
        let mut world = World::new();
        let platform = world.spawn().unwrap();
        let pillar = world.spawn().unwrap();
        for entity in [platform, pillar] {
            world.insert(entity, Transform::IDENTITY).unwrap();
        }
        let objects = [
            (platform, "Platform".to_owned()),
            (pillar, "Pillar".to_owned()),
        ];
        let mut editor = EditorPanels::new().unwrap();
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))),
            events,
            ..Default::default()
        };
        let initial = editor.show(input(vec![]), &mut world, &objects, None, None);
        let search = find_text(&initial.output.shapes, |text, _| {
            text == "Search objects..."
        });
        initial.output.drop_without_applying_deltas();
        let search = search.unwrap();
        for pressed in [true, false] {
            let click = egui::Event::PointerButton {
                pos: search,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            editor
                .show(
                    input(vec![egui::Event::PointerMoved(search), click]),
                    &mut world,
                    &objects,
                    None,
                    None,
                )
                .output
                .drop_without_applying_deltas();
        }
        assert!(editor.context().egui_wants_keyboard_input());
        let filtered = editor.show(
            input(vec![egui::Event::Text(" piL ".to_owned())]),
            &mut world,
            &objects,
            None,
            None,
        );
        let mut output = filtered.output;
        output.textures_delta.clear();
        assert_eq!(editor.object_filter, " piL ");
        assert_eq!(editor.selected, Some(platform));
        assert!(find_text(&output.shapes, |text, _| text == "Pillar").is_some());
        assert!(
            find_text(&output.shapes, |text, pos| text == "Platform"
                && pos.y < 324.0)
            .is_none()
        );
        assert!(
            find_text(&output.shapes, |text, pos| text == "Platform"
                && pos.y > 324.0)
            .is_some()
        );
    }

    #[test]
    fn toolbar_buttons_emit_each_prop_request() {
        let mut world = World::new();
        let mut editor = EditorPanels::new().unwrap();
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))),
            events,
            ..Default::default()
        };
        for (label, expected) in [
            ("Add Cube", StudioProp::Cube),
            ("Add Wall", StudioProp::Wall),
            ("Add Pillar", StudioProp::Pillar),
        ] {
            let frame = editor.show(input(vec![]), &mut world, &[], None, None);
            let point = find_text(&frame.output.shapes, |text, _| text == label);
            frame.output.drop_without_applying_deltas();
            let point = point.unwrap();
            let click = |pressed| egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            editor
                .show(
                    input(vec![egui::Event::PointerMoved(point), click(true)]),
                    &mut world,
                    &[],
                    None,
                    None,
                )
                .output
                .drop_without_applying_deltas();
            let result = editor.show(input(vec![click(false)]), &mut world, &[], None, None);
            let prop = result.add_prop;
            result.output.drop_without_applying_deltas();
            assert_eq!(prop, Some(expected));
        }
    }

    #[test]
    fn rounded_toolbar_places_only_the_clicked_prop_in_the_editable_project() {
        let mut world = World::new();
        let mut editor = EditorPanels::new().unwrap();
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))),
            events,
            ..Default::default()
        };
        for label in ["Add Sphere", "Add Capsule"] {
            for (simulating, paused, should_place) in [
                (false, false, true),
                (true, false, false),
                (true, true, false),
            ] {
                editor.simulating = simulating;
                editor.paused = paused;
                let frame = editor.show(input(vec![]), &mut world, &[], None, None);
                let point = find_text(&frame.output.shapes, |text, _| text == label);
                frame.output.drop_without_applying_deltas();
                let point = point.unwrap();
                let click = |pressed| egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                for events in [
                    vec![egui::Event::PointerMoved(point), click(true)],
                    vec![click(false)],
                ] {
                    editor
                        .show(input(events), &mut world, &[], None, None)
                        .output
                        .drop_without_applying_deltas();
                }
                assert_eq!(editor.add_sphere, should_place && label == "Add Sphere");
                assert_eq!(editor.add_capsule, should_place && label == "Add Capsule");
            }
        }
        editor.simulating = false;
        editor.files.demo_only = true;
        let frame = editor.show(input(vec![]), &mut world, &[], None, None);
        let has_button = find_text(&frame.output.shapes, |text, _| {
            matches!(text, "Add Sphere" | "Add Capsule")
        })
        .is_some();
        frame.output.drop_without_applying_deltas();
        assert!(!has_button);
    }

    #[test]
    fn panels_leave_a_viewport_and_clear_stale_selection() {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        let mut editor = EditorPanels::new().unwrap();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 540.0),
            )),
            ..Default::default()
        };
        let frame = editor.show(
            input.clone(),
            &mut world,
            &[(entity, "Block".to_owned())],
            Some(60.0),
            None,
        );
        assert!(frame.viewport.width() > 520.0 && frame.viewport.height() > 400.0);
        assert!(!frame.output.shapes.is_empty());
        frame.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(entity));
        let small = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 360.0),
            )),
            ..Default::default()
        };
        let frame = editor.show(
            small,
            &mut world,
            &[(entity, "Block".to_owned())],
            Some(60.0),
            None,
        );
        assert!(frame.viewport.width() > 300.0 && frame.viewport.height() > 280.0);
        frame.output.drop_without_applying_deltas();
        assert!(world.despawn(entity));
        editor
            .show(input, &mut world, &[], None, None)
            .output
            .drop_without_applying_deltas();
        assert_eq!(editor.selected, None);
    }

    #[test]
    fn rotate_toolbar_and_ring_update_the_inspector_and_respect_escape() {
        use mythraan_math::{
            camera::{Camera, reversed_perspective},
            glam::{Quat, Vec3},
        };
        use mythraan_runtime::{PixelRect, StudioKey};

        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        world.propagate_transforms().unwrap();
        let objects = [(entity, "Cube".to_owned())];
        let mut editor = EditorPanels::new().unwrap();
        let show = |editor: &mut EditorPanels,
                    world: &mut World,
                    events,
                    viewport: Option<ViewportInput<'_>>| {
            editor.show(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                    events,
                    ..Default::default()
                },
                world,
                &objects,
                None,
                viewport,
            )
        };
        let initial = show(&mut editor, &mut world, vec![], None);
        let rect = initial.viewport;
        let rotate = find_text(&initial.output.shapes, |text, _| text == "Rotate").unwrap();
        initial.output.drop_without_applying_deltas();
        let viewport = PixelRect::from_points(
            [rect.min.x, rect.min.y],
            [rect.max.x, rect.max.y],
            1.0,
            [1440, 900],
        )
        .unwrap();
        let [width, height] = viewport.size;
        let view = StudioView {
            viewport,
            camera: Camera::looking_at(Vec3::Z * 5.0, Vec3::ZERO, 3.0).unwrap(),
            projection: reversed_perspective(
                60.0_f32.to_radians(),
                width as f32 / height as f32,
                0.1,
            )
            .unwrap(),
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for pressed in [true, false] {
            show(
                &mut editor,
                &mut world,
                vec![egui::Event::PointerMoved(rotate), button(rotate, pressed)],
                Some(ViewportInput {
                    view,
                    click: !pressed,
                    events: &[],
                }),
            )
            .output
            .drop_without_applying_deltas();
        }
        let samples = crate::rotation::rings(view, Vec3::ZERO, 1.0)[2]
            .unwrap()
            .points();
        let [from, to, farther] =
            [samples[23], samples[25], samples[31]].map(|point| point.to_array());
        let press = |point: [f32; 2]| [StudioEvent::Primary(point, true)];
        let [pressed, moved, released, pressed_again, cancelled] = [
            press(from),
            [StudioEvent::Pointer(to)],
            [StudioEvent::Primary(to, false)],
            press(to),
            [StudioEvent::Key(StudioKey::Escape, true, false)],
        ];
        let mut drag_frame = |events: &[StudioEvent], click| {
            show(
                &mut editor,
                &mut world,
                vec![],
                Some(ViewportInput {
                    view,
                    click,
                    events,
                }),
            )
        };
        let before = drag_frame(&pressed, false);
        assert!(before.viewport_owns_input);
        before.output.drop_without_applying_deltas();
        let during = drag_frame(&moved, false);
        assert!(
            find_text(&during.output.shapes, |text, point| text.contains("15.000")
                && point.x > rect.right())
            .is_some()
        );
        during.output.drop_without_applying_deltas();
        let release = drag_frame(&released, true);
        assert!(release.viewport_owns_input);
        release.output.drop_without_applying_deltas();
        drag_frame(&pressed_again, false)
            .output
            .drop_without_applying_deltas();
        let further_move = [StudioEvent::Pointer(farther)];
        drag_frame(&further_move, false)
            .output
            .drop_without_applying_deltas();
        drag_frame(&cancelled, false)
            .output
            .drop_without_applying_deltas();
        let result = world.get::<Transform>(entity).unwrap();
        assert!(
            result
                .rotation
                .dot(Quat::from_rotation_z(15_f32.to_radians()))
                .abs()
                > 0.99999
        );
        assert_eq!(editor.selected, Some(entity));
    }

    #[test]
    fn scale_toolbar_draws_local_handles_and_updates_the_inspector_during_a_drag() {
        use mythraan_math::{
            camera::{Camera, reversed_perspective},
            glam::{Quat, Vec3},
        };
        use mythraan_runtime::{PixelRect, StudioKey};

        let mut world = World::new();
        let entity = world.spawn().unwrap();
        let start = Transform {
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::new(1.5, 0.8, 1.2),
            ..Transform::IDENTITY
        };
        world.insert(entity, start).unwrap();
        world.propagate_transforms().unwrap();
        let objects = [(entity, "Cube".to_owned())];
        let mut editor = EditorPanels::new().unwrap();
        let show = |editor: &mut EditorPanels,
                    world: &mut World,
                    events,
                    viewport: Option<ViewportInput<'_>>| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
                events,
                ..Default::default()
            };
            editor.show(raw, world, &objects, None, viewport)
        };
        let initial = show(&mut editor, &mut world, vec![], None);
        let rect = initial.viewport;
        let tool = find_text(&initial.output.shapes, |text, point| {
            text == "Scale" && point.y < rect.top()
        })
        .unwrap();
        initial.output.drop_without_applying_deltas();
        let viewport = PixelRect::from_points(
            [rect.min.x, rect.min.y],
            [rect.max.x, rect.max.y],
            1.0,
            [1440, 900],
        )
        .unwrap();
        let [width, height] = viewport.size;
        let view = StudioView {
            viewport,
            camera: Camera::looking_at(Vec3::new(4.0, 4.0, 6.0), Vec3::ZERO, 3.0).unwrap(),
            projection: reversed_perspective(
                60.0_f32.to_radians(),
                width as f32 / height as f32,
                0.1,
            )
            .unwrap(),
        };
        let input = |events, click| {
            Some(ViewportInput {
                view,
                click,
                events,
            })
        };
        for pressed in [true, false] {
            let button = egui::Event::PointerButton {
                pos: tool,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            show(
                &mut editor,
                &mut world,
                vec![egui::Event::PointerMoved(tool), button],
                input(&[], !pressed),
            )
            .output
            .drop_without_applying_deltas();
        }
        let handle = crate::scaling::handles(view, start, 1.0)[0].unwrap();
        let tip = crate::scaling::tip(handle);
        let grown = (handle.origin + 2.0 * (tip - handle.origin)).to_array();
        let opposite = (handle.origin - (tip - handle.origin)).to_array();
        let [press, grow, release, minimum, cancel] = [
            [StudioEvent::Primary(tip.to_array(), true)],
            [StudioEvent::Pointer(grown)],
            [StudioEvent::Primary(grown, false)],
            [StudioEvent::Pointer(opposite)],
            [StudioEvent::Key(StudioKey::Escape, true, false)],
        ];
        let grab = show(&mut editor, &mut world, vec![], input(&press, false));
        assert!(grab.viewport_owns_input);
        assert!(grab.output.shapes.iter().any(|clipped| matches!(&clipped.shape, egui::Shape::Rect(shape)
            if (shape.rect.center() - pos2(tip.x, tip.y)).length() < 0.01 && shape.rect.width() == crate::scaling::TIP_SIZE)));
        grab.output.drop_without_applying_deltas();
        let live = show(&mut editor, &mut world, vec![], input(&grow, false));
        assert!(
            find_text(&live.output.shapes, |text, point| text.contains("3.000")
                && point.x > rect.right())
            .is_some()
        );
        live.output.drop_without_applying_deltas();
        show(&mut editor, &mut world, vec![], input(&release, true))
            .output
            .drop_without_applying_deltas();
        let committed = *world.get::<Transform>(entity).unwrap();
        assert!((committed.scale.x - 3.0).abs() < 1e-5);
        show(&mut editor, &mut world, vec![], input(&press, false))
            .output
            .drop_without_applying_deltas();
        show(&mut editor, &mut world, vec![], input(&minimum, false))
            .output
            .drop_without_applying_deltas();
        assert_eq!(
            world.get::<Transform>(entity).unwrap().scale.x,
            crate::scaling::MIN_SCALE
        );
        show(&mut editor, &mut world, vec![], input(&cancel, false))
            .output
            .drop_without_applying_deltas();
        assert_eq!(world.get::<Transform>(entity), Some(&committed));
        assert_eq!(committed.rotation, start.rotation);
        assert_eq!(committed.translation, start.translation);
        assert_eq!(editor.selected, Some(entity));
    }

    #[test]
    fn viewport_click_updates_inspector_and_empty_click_clears_at_fractional_scale() {
        use mythraan_math::{
            camera::{Camera, reversed_perspective},
            glam::Vec3,
        };
        use mythraan_runtime::PixelRect;

        const SCALE: f32 = 1.5;
        let mut world = World::new();
        let platform = world.spawn().unwrap();
        let pillar = world.spawn().unwrap();
        for (entity, x) in [(platform, -1.75), (pillar, 0.0)] {
            world
                .insert(
                    entity,
                    Transform {
                        translation: Vec3::new(x, 1.0, -4.0),
                        ..Transform::IDENTITY
                    },
                )
                .unwrap();
        }
        world.propagate_transforms().unwrap();
        let objects = [
            (platform, "Platform".to_owned()),
            (pillar, "Pillar".to_owned()),
        ];
        let mut editor = EditorPanels::new().unwrap();
        let input = |events| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960.0, 600.0))),
                events,
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(SCALE);
            input
        };
        let run = |editor: &mut EditorPanels, world: &mut World, events, view| {
            editor.show(input(events), world, &objects, None, view)
        };
        let initial = run(&mut editor, &mut world, vec![], None);
        let rect = initial.viewport;
        initial.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(platform));
        let viewport = PixelRect::from_points(
            [rect.min.x, rect.min.y],
            [rect.max.x, rect.max.y],
            SCALE,
            [1440, 900],
        )
        .unwrap();
        let camera = Camera::looking_at(Vec3::Y, Vec3::new(0.0, 1.0, -4.0), 3.0).unwrap();
        let projection = reversed_perspective(
            60.0_f32.to_radians(),
            viewport.size[0] as f32 / viewport.size[1] as f32,
            0.1,
        )
        .unwrap();
        let view = StudioView {
            viewport,
            camera,
            projection,
        };
        let input_for = |view, click| ViewportInput {
            view,
            click,
            events: &[],
        };
        run(
            &mut editor,
            &mut world,
            vec![],
            Some(input_for(view, false)),
        )
        .output
        .drop_without_applying_deltas();

        let click =
            |editor: &mut EditorPanels, world: &mut World, point, presented: Option<StudioView>| {
                let button = |pressed| egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                run(
                    editor,
                    world,
                    vec![egui::Event::PointerMoved(point), button(true)],
                    presented.map(|view| input_for(view, false)),
                )
                .output
                .drop_without_applying_deltas();
                run(
                    editor,
                    world,
                    vec![button(false)],
                    presented.map(|view| input_for(view, true)),
                )
            };
        let picked = click(&mut editor, &mut world, rect.center(), Some(view));
        let heading = find_text(&picked.output.shapes, |text, _| text == "Inspector").unwrap();
        let inspector = find_text(&picked.output.shapes, |text, point| {
            text == "Pillar" && point.y > heading.y
        });
        let outlined = |frame: &PanelFrame| {
            frame.output.shapes.iter().any(|clipped| {
                clipped.clip_rect == frame.viewport
                    && matches!(&clipped.shape,
                    egui::Shape::LineSegment { stroke, .. } if stroke.color == ACCENT)
            })
        };
        assert!(outlined(&picked));
        picked.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(pillar));
        assert!(inspector.is_some());

        let empty = rect.left_top() + vec2(70.0, 70.0);
        click(&mut editor, &mut world, empty, None)
            .output
            .drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(pillar));
        run(
            &mut editor,
            &mut world,
            vec![],
            Some(input_for(view, false)),
        )
        .output
        .drop_without_applying_deltas();
        let cleared = click(&mut editor, &mut world, empty, Some(view));
        assert!(!outlined(&cleared));
        cleared.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, None);
    }

    #[test]
    fn object_list_click_and_inspector_drag_edit_only_the_selected_transform() {
        let mut world = World::new();
        let left = world.spawn().unwrap();
        let right = world.spawn().unwrap();
        for entity in [left, right] {
            world.insert(entity, Transform::IDENTITY).unwrap();
        }
        let mut editor = EditorPanels::new().unwrap();
        let objects = [(left, "Platform".to_owned()), (right, "Pillar".to_owned())];
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 540.0),
            )),
            events,
            ..Default::default()
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let initial = editor.show(input(vec![]), &mut world, &objects, None, None);
        let row = find_text(&initial.output.shapes, |text, _| text == "Pillar");
        let inspector = find_text(&initial.output.shapes, |text, _| text == "Inspector");
        initial.output.drop_without_applying_deltas();
        let row = row.unwrap();
        assert!(
            row.y < inspector.unwrap().y,
            "object rows must stay above the inspector"
        );
        editor
            .show(
                input(vec![egui::Event::PointerMoved(row), button(row, true)]),
                &mut world,
                &objects,
                None,
                None,
            )
            .output
            .drop_without_applying_deltas();
        let selected = editor.show(
            input(vec![button(row, false)]),
            &mut world,
            &objects,
            None,
            None,
        );
        let x_number = find_text(&selected.output.shapes, |text, pos| {
            pos.x > selected.viewport.right() && text.parse::<f32>() == Ok(0.0)
        });
        selected.output.drop_without_applying_deltas();
        assert_eq!(editor.selected, Some(right));
        let x_number = x_number.unwrap();
        let destination = x_number + egui::vec2(48.0, 0.0);
        for events in [
            vec![egui::Event::PointerMoved(x_number)],
            vec![button(x_number, true)],
            vec![egui::Event::PointerMoved(destination)],
            vec![button(destination, false)],
        ] {
            editor
                .show(input(events), &mut world, &objects, None, None)
                .output
                .drop_without_applying_deltas();
        }
        assert_eq!(world.get::<Transform>(left), Some(&Transform::IDENTITY));
        let changed = world.get::<Transform>(right).unwrap();
        assert!(changed.translation.x > 0.0);
        assert_eq!(changed.translation.y, 0.0);
        assert_eq!(changed.translation.z, 0.0);
        assert_eq!(changed.rotation, Transform::IDENTITY.rotation);
        assert_eq!(changed.scale, Transform::IDENTITY.scale);
        let expected = changed.to_matrix();
        world.propagate_transforms().unwrap();
        let global = world
            .get::<mythraan_math::transform::GlobalTransform>(right)
            .unwrap();
        assert_eq!(global.0, expected);
    }
}
