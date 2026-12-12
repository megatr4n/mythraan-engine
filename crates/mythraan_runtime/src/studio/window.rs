use std::{
    error::Error,
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

use mythraan_core::vfs::DirVfs;
use mythraan_ecs::{Entity, Schedule, World};
use mythraan_math::{camera::Camera, glam::Vec2, transform::Transform};
use mythraan_physics::PreviewSurface;
use mythraan_render::{
    FrameOutcome, PresentMode, Renderer, UiPainter,
    scene::{SceneOptions, SceneRenderer, SceneResources, scene_projection},
};
use mythraan_scene::SceneDocument;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use crate::{
    StudioInput, StudioLiftRequest, StudioOptions, StudioOverlay, StudioPreviewAction,
    StudioPreviewControl, StudioSceneRequest, StudioSceneResponse, StudioView,
    studio_edit::sync_model_parts,
    studio_outliner,
    studio_scene::is_studio_mesh,
    window::timing::{SceneTrace, Timing},
};

use super::{
    events::{Events, Fps, WalkShortcut, cursor},
    props::StudioProps,
    scene::Mode,
    simulation::Simulation,
    walk_collision::Obstacle,
    walk_controller::{WalkMode, colliders},
};

const EDITOR_TITLE: &str = "Mythraan Editor";
const SHADOW_DISTANCE: f64 = 16.0;
const RETRY_DELAY: Duration = Duration::from_millis(16);
const WALK_KEYS: [KeyCode; 6] = [
    KeyCode::KeyA,
    KeyCode::KeyD,
    KeyCode::KeyS,
    KeyCode::KeyW,
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
];

pub(super) fn run(
    mode: Mode,
    msaa4: bool,
    overlay: Option<Box<dyn StudioOverlay>>,
    options: StudioOptions,
) -> Result<(), Box<dyn Error>> {
    if overlay.is_some() {
        let walkthrough = if matches!(mode, Mode::Editor) {
            " F6 toggles Walk Mode."
        } else {
            ""
        };
        eprintln!(
            "WASD moves over the viewport. Hold the right mouse button to look. G toggles the grid.{walkthrough}"
        );
    } else {
        eprintln!(
            "Click to look around. WASD moves, Shift sprints, G toggles the grid, Esc releases the mouse."
        );
    }
    let mut app = App {
        mode,
        msaa4,
        active: None,
        overlay,
        options,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct App {
    mode: Mode,
    msaa4: bool,
    active: Option<Active>,
    overlay: Option<Box<dyn StudioOverlay>>,
    options: StudioOptions,
    error: Option<Box<dyn Error>>,
}

#[derive(Clone, Copy)]
struct SceneLighting {
    hdr: bool,
    ibl: bool,
    fog: bool,
    cascades: bool,
    shadow_distance: f64,
}

struct Active {
    window: Arc<Window>,
    renderer: Renderer<Window>,
    scene: SceneRenderer,
    lighting: SceneLighting,
    benchmark: Option<StudioMeasurements>,
    benchmark_finished: bool,
    world: World,
    motion: Option<Schedule>,
    previous_frame: Instant,
    camera: Camera,
    captured: bool,
    keys: [bool; 6],
    look: Vec2,
    occluded: bool,
    retry_at: Option<Instant>,
    grid_visible: bool,
    editor: Option<EditorWindow>,
}

struct StudioMeasurements {
    options: crate::StudioBenchmark,
    timing: Option<Timing>,
    extent: Option<([u32; 2], crate::PixelRect)>,
    present: PresentMode,
}

impl StudioMeasurements {
    fn record(
        &mut self,
        lighting: SceneLighting,
        extent: [u32; 2],
        viewport: crate::PixelRect,
        started: Instant,
        timing: mythraan_render::FrameTiming,
        stats: mythraan_render::scene::SceneFrameStats,
    ) -> std::io::Result<bool> {
        if let Some(fixed) = self.extent {
            if fixed != (extent, viewport) {
                return Err(std::io::Error::other(
                    "Studio benchmark viewport moved or resized",
                ));
            }
        } else {
            self.extent = Some((extent, viewport));
            eprintln!(
                "studio_benchmark hdr={} ibl={} fog={} present={:?} drawable={}x{} viewport={}x{} samples=1 shadow_map={} shadow_filter=pcf gpu_completion={} shadow_mode={} shadow_distance_m={}",
                if lighting.hdr { "on" } else { "off" },
                if lighting.ibl { "on" } else { "off" },
                if lighting.fog { "on" } else { "off" },
                self.present,
                extent[0],
                extent[1],
                viewport.size[0],
                viewport.size[1],
                if lighting.cascades {
                    "1024+2048"
                } else {
                    "2048"
                },
                self.options.gpu_completion,
                if lighting.cascades {
                    "cascaded"
                } else {
                    "single"
                },
                lighting.shadow_distance,
            );
        }
        self.timing
            .get_or_insert_with(|| Timing::new(true, Some(self.options.trace.clone())))
            .presented(
                Instant::now(),
                started.elapsed(),
                timing,
                None,
                Some(SceneTrace::static_scene(stats)),
            )
    }
}

struct EditorWindow {
    painter: UiPainter,
    events: Events,
    fps: Fps,
    started: Instant,
    objects: Vec<(Entity, String)>,
    props: StudioProps,
    presented: Option<StudioView>,
    model_updates: Vec<(Entity, Transform)>,
    walk_enabled: bool,
    walking: Option<WalkMode>,
    simulation: Simulation,
    colliders: Vec<Obstacle>,
}

enum PreviewRequest {
    Group(StudioPreviewAction),
    Lift(StudioLiftRequest),
    Control(StudioPreviewControl),
}

impl PreviewRequest {
    fn take(overlay: &mut dyn StudioOverlay) -> Option<Self> {
        let preview = overlay.take_preview_action();
        let lift = overlay.take_lift_request();
        let control = overlay.take_preview_control();
        preview
            .map(Self::Group)
            .or_else(|| lift.map(Self::Lift))
            .or_else(|| control.map(Self::Control))
    }
}

impl EditorWindow {
    fn simulate(
        &mut self,
        world: &mut World,
        overlay: &mut dyn StudioOverlay,
        request: Option<PreviewRequest>,
        elapsed: Duration,
    ) {
        let was_active = self.simulation.active();
        let was_paused = self.simulation.paused();
        let surface = |entity| PreviewSurface {
            restitution: overlay.preview_restitution(world, entity),
            friction: overlay.preview_friction(world, entity),
        };
        let mass = |entity| overlay.preview_mass(world, entity);
        let result = match request {
            Some(PreviewRequest::Group(StudioPreviewAction::Start(entities))) => self
                .simulation
                .start_preview(world, entities, None, self.walking.is_some(), surface, mass),
            Some(PreviewRequest::Lift(lift)) => self.simulation.start_preview(
                world,
                lift.participants,
                Some(lift.platform),
                self.walking.is_some(),
                surface,
                mass,
            ),
            Some(PreviewRequest::Group(StudioPreviewAction::Stop)) => {
                self.simulation.stop(world);
                Ok(())
            }
            Some(PreviewRequest::Control(control)) => {
                self.simulation.control(world, control, elapsed)
            }
            None => self.simulation.advance(world, elapsed),
        };
        let active = self.simulation.active();
        if was_active != active {
            self.presented = None;
            overlay.simulation_active(active);
        }
        let paused = self.simulation.paused();
        if was_paused != paused {
            overlay.simulation_paused(paused);
        }
        if let Err(error) = result {
            overlay.simulation_failed(&error.to_string());
        }
    }
}

async fn prepare_scene(
    renderer: &mut Renderer<Window>,
    resources: SceneResources,
    mode: &Mode,
    msaa4: bool,
    lighting: SceneLighting,
) -> Result<SceneRenderer, mythraan_render::GpuError> {
    let mut scene = if lighting.hdr {
        renderer.prepare_hdr_scene(resources).await?
    } else {
        renderer.prepare_scene(resources).await?
    };
    if lighting.ibl {
        renderer
            .enable_studio_ibl(&mut scene, lighting.shadow_distance)
            .await?;
    } else {
        renderer
            .enable_scene_shadows(&mut scene, lighting.shadow_distance, true)
            .await?;
    }
    if lighting.cascades {
        renderer.enable_studio_shadow_cascades(&mut scene).await?;
    }
    match mode {
        Mode::Studio(daylight) => scene.set_editor_daylight(daylight.direction())?,
        Mode::Editor | Mode::PhysicsDemo(_) | Mode::LayoutPreview | Mode::ModelPreview(_) => {
            scene.set_editor_daylight(super::scene::Daylight::Side.direction())?;
        }
        Mode::Courtyard => {}
    }
    if matches!(
        mode,
        Mode::Editor | Mode::PhysicsDemo(_) | Mode::LayoutPreview
    ) {
        renderer.enable_scene_layout_preview(&mut scene).await?;
    } else if msaa4 {
        renderer
            .enable_scene_editor_viewport_msaa4(&mut scene)
            .await?;
    } else {
        renderer.enable_scene_editor_viewport(&mut scene).await?;
    }
    scene.set_distance_fog(lighting.fog);
    Ok(scene)
}

async fn prepare_project_scene(
    renderer: &mut Renderer<Window>,
    mount: &DirVfs,
    document: &SceneDocument,
    lighting: SceneLighting,
) -> Result<(World, SceneRenderer, StudioProps), Box<dyn Error>> {
    let catalog = StudioProps::load_project_document(mount, document)?;
    let mut scene =
        prepare_scene(renderer, catalog.resources, &Mode::Editor, false, lighting).await?;
    let mut props = catalog.props;
    for model in catalog.models {
        let parts = renderer
            .register_scene_pbr_model(&mut scene, model.parts)
            .await
            .map_err(|(stage, error)| {
                std::io::Error::other(format!(
                    "model {} '{}' at {stage:?}: {error}",
                    model.id, model.path
                ))
            })?;
        props.remember_model(model.id, model.bounds, parts);
    }
    let world = props.restore_document(document)?;
    Ok((world, scene, props))
}

impl Active {
    fn open(
        event_loop: &ActiveEventLoop,
        mode: &Mode,
        msaa4: bool,
        editor: bool,
        options: &StudioOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let attributes = Window::default_attributes();
        let attributes = if matches!(mode, Mode::LayoutPreview) {
            attributes
                .with_title("Mythraan Layout Preview")
                .with_inner_size(PhysicalSize::new(1440, 900))
                .with_min_inner_size(LogicalSize::new(320.0, 250.0))
        } else if editor {
            attributes
                .with_title(match mode {
                    Mode::PhysicsDemo(super::physics_demo::PhysicsDemo::Sphere) => {
                        "Mythraan Editor — Sphere Demo"
                    }
                    Mode::PhysicsDemo(super::physics_demo::PhysicsDemo::Capsule) => {
                        "Mythraan Editor — Capsule Demo"
                    }
                    _ => EDITOR_TITLE,
                })
                .with_inner_size(PhysicalSize::new(1440, 900))
                .with_min_inner_size(LogicalSize::new(480.0, 270.0))
        } else {
            attributes
                .with_title(match mode {
                    Mode::Studio(_) => "Mythraan Viewport",
                    Mode::Courtyard => "Mythraan Walkthrough",
                    Mode::ModelPreview(_) => "Mythraan Model Preview",
                    Mode::Editor | Mode::PhysicsDemo(_) | Mode::LayoutPreview => "Mythraan Editor",
                })
                .with_inner_size(PhysicalSize::new(960, 540))
        };
        let window = Arc::new(event_loop.create_window(attributes)?);
        let size = window.inner_size();
        let (mut world, resources, camera) = mode.setup()?;
        let motion = matches!(mode, Mode::Courtyard).then(|| super::scene::motion(&mut world));
        let studio = matches!(mode, Mode::Editor | Mode::PhysicsDemo(_));
        let lighting = SceneLighting {
            hdr: options.hdr,
            ibl: studio && options.ibl,
            fog: studio && options.fog,
            cascades: studio && options.cascaded_shadows,
            shadow_distance: options.shadow_distance.unwrap_or(
                if studio && options.cascaded_shadows {
                    30.0
                } else {
                    SHADOW_DISTANCE
                },
            ),
        };
        if lighting.cascades && lighting.shadow_distance != 30.0 {
            return Err(std::io::Error::other("cascaded shadows have a fixed 30 m range").into());
        }
        let present = if options.immediate {
            PresentMode::Immediate
        } else {
            PresentMode::Vsync
        };
        let (renderer, scene) = block_on(async {
            let mut renderer =
                Renderer::new(Arc::clone(&window), [size.width, size.height], present).await?;
            let scene = prepare_scene(&mut renderer, resources, mode, msaa4, lighting).await?;
            Ok::<_, mythraan_render::GpuError>((renderer, scene))
        })?;
        if options.benchmark.is_some() {
            eprintln!("{}", renderer.adapter_report()?);
        }
        let editor = if editor {
            let props = StudioProps::new(&mut world)?;
            Some(EditorWindow {
                painter: if options.hdr {
                    block_on(renderer.prepare_display_ui())?
                } else {
                    block_on(renderer.prepare_ui())?
                },
                events: Events::default(),
                fps: Fps::default(),
                started: Instant::now(),
                objects: studio_outliner(&world),
                props,
                presented: None,
                model_updates: Vec::new(),
                walk_enabled: matches!(mode, Mode::Editor),
                walking: None,
                simulation: Simulation::default(),
                colliders: Vec::new(),
            })
        } else {
            None
        };
        Ok(Self {
            window,
            renderer,
            scene,
            lighting,
            benchmark: options.benchmark.clone().map(|options| StudioMeasurements {
                options,
                timing: None,
                extent: None,
                present,
            }),
            benchmark_finished: false,
            world,
            motion,
            previous_frame: Instant::now(),
            camera,
            captured: false,
            keys: [false; 6],
            look: Vec2::ZERO,
            occluded: false,
            retry_at: None,
            grid_visible: true,
            editor,
        })
    }

    fn visible(&self) -> bool {
        let size = self.window.inner_size();
        !self.occluded
            && self.window.is_minimized() != Some(true)
            && size.width != 0
            && size.height != 0
    }

    fn draw(&mut self, overlay: Option<&mut Box<dyn StudioOverlay>>) -> Result<(), Box<dyn Error>> {
        let now = Instant::now();
        let elapsed =
            now.saturating_duration_since(std::mem::replace(&mut self.previous_frame, now));
        let seconds = elapsed.as_secs_f32().min(0.1);
        if let Some(motion) = &mut self.motion {
            super::scene::advance(&mut self.world, motion, seconds)?;
        }
        let outcome = if let (Some(editor), Some(overlay)) = (&mut self.editor, overlay) {
            let size = self.window.inner_size();
            let simulation =
                PreviewRequest::take(overlay.as_mut()).filter(|_| self.benchmark.is_none());
            let allow_edits = !editor.simulation.active() && simulation.is_none();
            let resize = overlay.take_capsule_resize();
            if !editor.simulation.active()
                && self.benchmark.is_none()
                && let Some((entity, size)) = resize
                && let Err(error) = block_on(editor.props.resize_capsule(
                    &mut self.world,
                    entity,
                    size,
                    &mut self.renderer,
                    &mut self.scene,
                ))
            {
                overlay.capsule_resize_failed(entity, &error.to_string());
            }
            if allow_edits && let Some(request) = overlay.take_scene_request() {
                let result = if let StudioSceneRequest::Replace(document) = &request
                    && let Some(mount) = overlay
                        .scene_project()
                        .or_else(|| editor.props.textured_mount())
                    && (editor.props.has_textured_assets()
                        || document
                            .objects()
                            .iter()
                            .any(|object| !is_studio_mesh(object.mesh)))
                {
                    match block_on(prepare_project_scene(
                        &mut self.renderer,
                        mount,
                        document,
                        self.lighting,
                    )) {
                        Ok((world, mut scene, mut props)) => {
                            props.inherit_mount(&editor.props, mount);
                            if !self.grid_visible {
                                scene.toggle_editor_grid();
                            }
                            editor.objects = studio_outliner(&world);
                            editor.props = props;
                            self.scene = scene;
                            self.world = world;
                            Some(Ok(StudioSceneResponse::Replaced))
                        }
                        Err(error) => {
                            if self.benchmark.is_some() {
                                return Err(error);
                            }
                            overlay.scene_asset_open_failed(&error.to_string());
                            None
                        }
                    }
                } else {
                    Some(editor.props.document_request(
                        &mut self.world,
                        &mut editor.objects,
                        request,
                    ))
                };
                if let Some(result) = result {
                    if self.benchmark.is_some()
                        && let Err(error) = result
                    {
                        return Err(error.into());
                    }
                    if matches!(result, Ok(StudioSceneResponse::Replaced)) {
                        editor.presented = None;
                    }
                    overlay.scene_request_finished(result);
                }
            }
            if allow_edits && let Some((mount, path)) = overlay.take_glb_import() {
                let result = editor
                    .props
                    .import_glb(&mut self.world, &mount, &path, |mesh| {
                        block_on(self.renderer.register_scene_mesh(&mut self.scene, mesh))
                    });
                if result.is_ok() {
                    editor.presented = None;
                }
                overlay.glb_import_finished(&mut self.world, result);
                editor.objects = studio_outliner(&self.world);
            }
            if allow_edits && let Some((mount, path)) = overlay.take_textured_import() {
                let result =
                    editor
                        .props
                        .import_textured(&mut self.world, &mount, &path, |parts| {
                            block_on(
                                self.renderer
                                    .register_scene_pbr_model(&mut self.scene, parts),
                            )
                        });
                if result.is_ok() {
                    editor.presented = None;
                }
                overlay.textured_import_finished(&mut self.world, result);
                editor.objects = studio_outliner(&self.world);
            }
            self.world.advance_change_tick()?;
            editor.simulate(&mut self.world, overlay.as_mut(), simulation, elapsed);
            editor
                .objects
                .retain(|(entity, _)| self.world.is_alive(*entity));
            overlay.presented_view(editor.presented.take());
            let mut frame = overlay.frame(
                StudioInput {
                    extent: [size.width, size.height],
                    scale: self.window.scale_factor() as f32,
                    focused: editor.events.focused,
                    time: editor.started.elapsed().as_secs_f64(),
                    fps: if self.benchmark.is_none() {
                        editor.fps.value
                    } else {
                        None
                    },
                    events: &editor.events.pending,
                    objects: &editor.objects,
                },
                &mut self.world,
            );
            if overlay.take_outliner_refresh() {
                editor.objects = studio_outliner(&self.world);
            }
            block_on(editor.props.retire_capsule_meshes(
                &self.world,
                &mut self.renderer,
                &mut self.scene,
            ))?;
            editor.events.pending.clear();
            editor.events.viewport = Some(frame.viewport);
            editor.events.wants_keyboard = frame.wants_keyboard;
            self.window.set_cursor(cursor(frame.cursor));
            if !editor.events.camera_allowed() {
                editor.events.set_looking(false);
                self.keys = [false; 6];
                self.look = Vec2::ZERO;
            }
            if frame.toggle_grid && self.benchmark.is_none() {
                self.grid_visible = !self.grid_visible;
                self.scene.toggle_editor_grid();
            }
            let add_sphere = overlay.take_add_sphere();
            let add_capsule = overlay.take_add_capsule();
            if self.benchmark.is_none()
                && !editor.simulation.active()
                && let Some(placement) = if add_capsule {
                    Some(editor.props.add_capsule(&mut self.world))
                } else if add_sphere {
                    Some(editor.props.add_sphere(&mut self.world))
                } else {
                    frame
                        .add_prop
                        .map(|prop| editor.props.add(&mut self.world, prop))
                }
            {
                match placement {
                    Ok(object) => {
                        overlay.prop_placed(&self.world, object.0);
                        editor.objects.push(object);
                    }
                    Err(error) => eprintln!("could not add studio object: {error}"),
                }
            }
            sync_model_parts(&mut self.world, &mut editor.model_updates);
            self.world.propagate_transforms()?;
            if let Some(walking) = &mut editor.walking {
                if editor.events.camera_allowed() {
                    let (movement, sprint) = walk_input(self.keys);
                    let look = std::mem::take(&mut self.look);
                    if movement != Vec2::ZERO {
                        colliders::refresh(&self.world, &mut editor.colliders);
                    }
                    walking.advance(
                        &mut self.camera,
                        movement,
                        look,
                        sprint,
                        elapsed,
                        &editor.colliders,
                    );
                } else {
                    walking.clear_motion_credit();
                }
            } else if self.benchmark.is_none() {
                walk_camera(&mut self.camera, self.keys, &mut self.look, seconds);
            }
            if self.benchmark.is_none()
                && overlay.show_colliders()
                && let Some(projection) = scene_projection(frame.viewport.size)
            {
                let view = StudioView {
                    camera: self.camera,
                    projection,
                    viewport: frame.viewport,
                };
                let colliders = editor.simulation.colliders(&self.world);
                overlay.append_colliders(view, &self.world, colliders.as_deref(), &mut frame.ui);
            }
            self.window.pre_present_notify();
            let (outcome, timing, stats) = block_on(
                self.renderer.draw_studio_timed(
                    &mut self.scene,
                    &self.world,
                    self.camera,
                    (frame.viewport, &mut editor.painter, &frame.ui),
                    self.benchmark
                        .as_ref()
                        .is_some_and(|bench| bench.options.gpu_completion),
                ),
            )?;
            if outcome == FrameOutcome::Presented {
                if let (Some(benchmark), Some(timing), Some(stats)) =
                    (&mut self.benchmark, timing, stats)
                {
                    self.benchmark_finished = benchmark.record(
                        self.lighting,
                        [size.width, size.height],
                        frame.viewport,
                        now,
                        timing,
                        stats,
                    )?;
                }
                editor.fps.presented(Instant::now());
                if editor.events.focused {
                    editor.presented =
                        scene_projection(frame.viewport.size).map(|projection| StudioView {
                            camera: self.camera,
                            projection,
                            viewport: frame.viewport,
                        });
                }
            }
            outcome
        } else {
            walk_camera(&mut self.camera, self.keys, &mut self.look, seconds);
            self.window.pre_present_notify();
            block_on(self.renderer.draw_scene_timed(
                &mut self.scene,
                &self.world,
                self.camera,
                SceneOptions::default(),
            ))?
            .0
        };
        self.retry_at = match outcome {
            FrameOutcome::Presented => None,
            FrameOutcome::Deferred | FrameOutcome::Recreated => Some(Instant::now() + RETRY_DELAY),
        };
        Ok(())
    }

    fn apply_walk_shortcut(&mut self, key: KeyCode, pressed: bool, repeat: bool) -> bool {
        let Some(editor) = self
            .editor
            .as_mut()
            .filter(|editor| editor.walk_enabled && !editor.simulation.active())
        else {
            return false;
        };
        let Some(request) =
            editor
                .events
                .walk_shortcut(key, pressed, repeat, editor.walking.is_some())
        else {
            return false;
        };
        match request {
            WalkShortcut::Enter => {
                colliders::refresh(&self.world, &mut editor.colliders);
                editor.walking = WalkMode::enter(&mut self.camera, &editor.colliders);
                if editor.walking.is_some() {
                    self.window.set_title("Mythraan Editor — Walk Mode");
                } else {
                    eprintln!("Walk Mode needs clear ground below the current camera position.");
                }
            }
            WalkShortcut::Exit => {
                if let Some(walking) = editor.walking.take() {
                    walking.leave(&mut self.camera);
                    self.window.set_title(EDITOR_TITLE);
                }
            }
        }
        editor.events.set_looking(false);
        editor.presented = None;
        self.keys = [false; 6];
        self.look = Vec2::ZERO;
        self.previous_frame = Instant::now();
        self.window.request_redraw();
        true
    }

    fn route_editor_event(&mut self, event: &WindowEvent) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let previous = editor.events.pointer();
        editor.events.collect(event);
        match event {
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                editor.events.set_looking(state.is_pressed());
            }
            WindowEvent::CursorMoved { .. } => {
                self.look += Vec2::from_array(editor.events.camera_delta(previous))
                    * (-0.002 / self.window.scale_factor() as f32);
            }
            WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::Focused(false)
            | WindowEvent::Occluded(true) => {
                editor.events.viewport = None;
                editor.presented = None;
            }
            _ => {}
        }
        if !editor.events.camera_allowed() {
            editor.events.set_looking(false);
            self.keys = [false; 6];
            self.look = Vec2::ZERO;
            if let Some(walking) = &mut editor.walking {
                walking.clear_motion_credit();
            }
        }
    }

    fn capture(&mut self, enabled: bool) {
        let result = if enabled {
            self.window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            self.window.set_cursor_grab(CursorGrabMode::None)
        };
        if let Err(error) = result {
            eprintln!("could not change walkthrough cursor capture: {error}");
            if enabled {
                return;
            }
        }
        self.window.set_cursor_visible(!enabled);
        self.captured = enabled;
        self.keys = [false; 6];
        self.look = Vec2::ZERO;
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if self.captured {
            self.capture(false);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.active.is_none() {
            match Active::open(
                event_loop,
                &self.mode,
                self.msaa4,
                self.overlay.is_some(),
                &self.options,
            ) {
                Ok(window) => self.active = Some(window),
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.active = None;
        if let Some(overlay) = &mut self.overlay {
            overlay.simulation_active(false);
            overlay.simulation_paused(false);
            overlay.replace_surface();
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && let Some(active) = self.active.as_mut().filter(|active| active.captured)
            && x.is_finite()
            && y.is_finite()
        {
            active.look += Vec2::new(x as f32, y as f32) * -0.002;
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|active| active.window.id() == id)
        else {
            return;
        };
        let capture_click = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            }
        ) && !active.captured
            && active.editor.is_none();
        if active.benchmark.is_some()
            && matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::CursorMoved { .. }
            )
        {
            return;
        }
        if let WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } = &event
            && let PhysicalKey::Code(key) = event.physical_key
            && active.apply_walk_shortcut(key, event.state.is_pressed(), event.repeat)
        {
            return;
        }
        active.route_editor_event(&event);
        let result = match event {
            WindowEvent::CloseRequested => {
                if let (Some(editor), Some(overlay)) = (&mut active.editor, &mut self.overlay)
                    && editor.simulation.active()
                {
                    editor.simulate(
                        &mut active.world,
                        overlay.as_mut(),
                        Some(PreviewRequest::Group(StudioPreviewAction::Stop)),
                        Duration::ZERO,
                    );
                }
                if let Some(overlay) = &mut self.overlay
                    && !overlay.close_requested()
                {
                    if active.window.is_minimized() == Some(true) {
                        active.window.set_minimized(false);
                    }
                    active.window.request_redraw();
                    return;
                }
                event_loop.exit();
                return;
            }
            WindowEvent::Occluded(occluded) => {
                active.occluded = occluded;
                if occluded && let Some(editor) = &mut active.editor {
                    editor.fps = Fps::default();
                }
                Ok(())
            }
            WindowEvent::Focused(false) if active.captured => {
                active.capture(false);
                Ok(())
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if capture_click => {
                active.capture(true);
                Ok(())
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let pressed = event.state.is_pressed();
                if event.physical_key == PhysicalKey::Code(KeyCode::KeyG)
                    && pressed
                    && !event.repeat
                    && (active.captured
                        || active
                            .editor
                            .as_ref()
                            .is_none_or(|editor| !editor.events.wants_keyboard))
                {
                    active.grid_visible = !active.grid_visible;
                    active.scene.toggle_editor_grid();
                } else if event.physical_key == PhysicalKey::Code(KeyCode::Escape) && pressed {
                    if let Some(editor) = &mut active.editor {
                        editor.events.set_looking(false);
                        active.keys = [false; 6];
                        active.look = Vec2::ZERO;
                    } else if active.captured {
                        active.capture(false);
                    }
                } else if let Some(index) = WALK_KEYS
                    .iter()
                    .position(|key| event.physical_key == PhysicalKey::Code(*key))
                {
                    let camera_allowed = active
                        .editor
                        .as_ref()
                        .map_or(active.captured, |editor| editor.events.camera_allowed());
                    active.keys[index] = pressed && camera_allowed;
                }
                Ok(())
            }
            WindowEvent::Resized(size) => active
                .renderer
                .resize([size.width, size.height])
                .map_err(Into::into),
            WindowEvent::RedrawRequested if active.visible() => active.draw(self.overlay.as_mut()),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.error = Some(error);
            event_loop.exit();
        } else if active.benchmark_finished
            || self
                .overlay
                .as_deref()
                .is_some_and(StudioOverlay::should_close)
        {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
        if let Some(active) = self.active.as_ref().filter(|active| active.visible()) {
            match active.retry_at {
                Some(retry_at) if retry_at > Instant::now() => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(retry_at));
                }
                _ => active.window.request_redraw(),
            }
        }
    }
}

fn walk_input(keys: [bool; 6]) -> (Vec2, bool) {
    let [left, right, back, forward, _, _] = keys.map(i8::from);
    (
        Vec2::new(f32::from(right - left), f32::from(forward - back)),
        keys[4] || keys[5],
    )
}

fn walk_camera(camera: &mut Camera, keys: [bool; 6], look: &mut Vec2, elapsed: f32) {
    let (movement, sprint) = walk_input(keys);
    super::scene::walk(camera, movement, std::mem::take(look), elapsed, sprint);
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWake(std::thread::Thread);
    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}

#[cfg(test)]
mod preview_request_tests {
    use super::*;

    struct Overlay {
        preview: Option<StudioPreviewAction>,
        control: Option<StudioPreviewControl>,
    }

    impl StudioOverlay for Overlay {
        fn replace_surface(&mut self) {}

        fn take_preview_action(&mut self) -> Option<StudioPreviewAction> {
            self.preview.take()
        }

        fn take_preview_control(&mut self) -> Option<StudioPreviewControl> {
            self.control.take()
        }

        fn frame(&mut self, _: StudioInput<'_>, _: &mut World) -> crate::StudioFrame {
            unreachable!("only the preview request is exercised")
        }
    }

    #[test]
    fn stop_takes_precedence_and_discards_a_pending_manual_step() {
        let mut overlay = Overlay {
            preview: Some(StudioPreviewAction::Stop),
            control: Some(StudioPreviewControl::Step),
        };
        assert!(matches!(
            PreviewRequest::take(&mut overlay),
            Some(PreviewRequest::Group(StudioPreviewAction::Stop))
        ));
        assert!(PreviewRequest::take(&mut overlay).is_none());
    }
}
