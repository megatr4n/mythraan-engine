use std::sync::Arc;

use mythraan_core::vfs::DirVfs;
use mythraan_ecs::{Entity, World};
use mythraan_math::{camera::Camera, glam::Mat4};
pub use mythraan_render::{PixelRect, UiFrame, UiMesh, UiTextureUpdate, UiVertex};

use crate::{StudioSceneError, StudioSceneRequest, StudioSceneResponse};

/// Modifier state for editor keyboard and pointer events.
#[derive(Clone, Copy, Default)]
pub struct StudioModifiers {
    /// Shift key.
    pub shift: bool,
    /// Control key.
    pub control: bool,
    /// Alt or Option key.
    pub alt: bool,
    /// macOS Command key.
    pub command: bool,
}

/// Keys handled by the editor widgets.
#[derive(Clone, Copy)]
pub enum StudioKey {
    /// Confirm editing.
    Enter,
    /// Cancel editing.
    Escape,
    /// Move keyboard focus.
    Tab,
    /// Delete the preceding character.
    Backspace,
    /// Delete the following character.
    Delete,
    /// Move to the start.
    Home,
    /// Move to the end.
    End,
    /// Move left.
    Left,
    /// Move right.
    Right,
    /// Move up.
    Up,
    /// Move down.
    Down,
    /// Select all with Command.
    A,
    /// Undo with Command, or redo with Shift and Command.
    Z,
}

/// Ordered input collected from the native editor window.
pub enum StudioEvent {
    /// Pointer moved in physical pixels.
    Pointer([f32; 2]),
    /// Left mouse button changed state at a physical pixel position.
    Primary([f32; 2], bool),
    /// Pointer no longer interacts with panels.
    PointerGone,
    /// The viewport captured the pointer for camera control.
    CameraCapture,
    /// Relative scroll deltas and whether they are in lines.
    Scroll([f32; 2], bool),
    /// Logical navigation key, down state, and repeat flag.
    Key(StudioKey, bool, bool),
    /// Printable input from the platform.
    Text(String),
    /// Current keyboard modifiers.
    Modifiers(StudioModifiers),
    /// Window focus changed.
    Focus(bool),
}

/// Window state supplied to the editor for one frame.
pub struct StudioInput<'a> {
    /// Current drawable width and height.
    pub extent: [u32; 2],
    /// Physical pixels per point.
    pub scale: f32,
    /// Whether the window currently has keyboard focus.
    pub focused: bool,
    /// Time since editor startup in seconds.
    pub time: f64,
    /// Frames per second from recently presented frames.
    pub fps: Option<f64>,
    /// Ordered events since the last frame.
    pub events: &'a [StudioEvent],
    /// Named scene objects, in list order.
    pub objects: &'a [(Entity, String)],
}

/// Cursor shapes used by editor widgets.
#[derive(Default)]
pub enum StudioCursor {
    /// Default arrow.
    #[default]
    Default,
    /// Clickable control.
    Hand,
    /// Text input.
    Text,
    /// Horizontal numeric drag.
    Resize,
}

/// Props the studio can instantiate with its existing mesh and material.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StudioProp {
    /// A one-metre cube.
    Cube,
    /// A low wall with a thin footprint.
    Wall,
    /// A narrow vertical pillar.
    Pillar,
}

/// A Studio physics action to apply at the next frame boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StudioSimulationRequest {
    /// Simulate the selected prop at its authored transform.
    Start(Entity),
    /// Restore the authored transform and end the preview.
    Stop,
}

/// A Studio action for the next frame's simulation group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StudioSimulationAction {
    /// Simulates the given live props in one world at their authored poses.
    Start(Vec<Entity>),
    /// Restores the preview group's authored poses and ends simulation.
    Stop,
}

/// Physics role of a Studio preview participant.
pub use mythraan_physics::BoxMotion as StudioBodyMotion;

/// A frame-boundary request with explicit roles for the preview group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StudioPreviewAction {
    /// Starts all participants together with their specified body roles.
    Start(Vec<(Entity, StudioBodyMotion)>),
    /// Restores the authored poses and stops the preview.
    Stop,
}

/// Controls an active Studio physics preview at a frame boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudioPreviewControl {
    /// Holds the current poses and discards elapsed time while paused.
    Pause,
    /// Restarts automatic ticks without catching up on paused time.
    Resume,
    /// Publishes one fixed tick while paused.
    Step,
}

/// Starts a simulation with one kinematic lift and at least one dynamic participant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioLiftRequest {
    /// The group, including the platform in a `Static` slot.
    pub participants: Vec<(Entity, StudioBodyMotion)>,
    /// The static participant to move along the lift trajectory.
    pub platform: Entity,
}

/// Draw and input requests produced by the editor.
pub struct StudioFrame {
    /// Meshes and atlas changes for the whole native window.
    pub ui: UiFrame,
    /// Physical viewport for the scene.
    pub viewport: PixelRect,
    /// Toggles the grid when true.
    pub toggle_grid: bool,
    /// Places a prop at the scene's frame boundary.
    pub add_prop: Option<StudioProp>,
    /// Whether keyboard shortcuts should be routed to the UI.
    pub wants_keyboard: bool,
    /// Pointer shape while camera capture is inactive.
    pub cursor: StudioCursor,
}

/// Camera and physical viewport for a Studio scene frame.
#[derive(Clone, Copy)]
pub struct StudioView {
    /// Camera used to draw the scene.
    pub camera: Camera,
    /// Reversed-Z projection used with this camera.
    pub projection: Mat4,
    /// Scene rectangle in drawable pixels.
    pub viewport: PixelRect,
}

/// Editor callback implemented above the native runtime layer.
pub trait StudioOverlay {
    /// Drops any retained graphics state after the native window is discarded.
    fn replace_surface(&mut self);

    /// Notifies the editor of a successfully placed prop.
    fn prop_added(&mut self, _entity: Entity) {}

    /// Notifies the editor after placement, with the live world available for history.
    fn prop_placed(&mut self, _world: &World, entity: Entity) {
        self.prop_added(entity);
    }

    /// Takes a request from the current editor frame to add a sphere.
    fn take_add_sphere(&mut self) -> bool {
        false
    }

    /// Takes a request from the current editor frame to add a capsule.
    fn take_add_capsule(&mut self) -> bool {
        false
    }

    /// Takes an accepted radius and height edit for a live capsule.
    fn take_capsule_resize(&mut self) -> Option<(Entity, crate::StudioCapsuleSize)> {
        None
    }

    /// Reports a preview mesh or size update that could not be applied.
    fn capsule_resize_failed(&mut self, _entity: Entity, _error: &str) {}

    /// Requests a rebuild of the runtime outliner after a structural edit.
    fn take_outliner_refresh(&mut self) -> bool {
        false
    }

    /// Returns whether a native close request can exit immediately.
    fn close_requested(&mut self) -> bool {
        true
    }

    /// Returns whether a deferred close has been approved by the overlay.
    fn should_close(&self) -> bool {
        false
    }

    /// Takes a pending Start or Stop action before the next frame's edits.
    fn take_simulation_request(&mut self) -> Option<StudioSimulationRequest> {
        None
    }

    /// Takes a group action, adapting single-prop requests from existing overlays by default.
    fn take_simulation_action(&mut self) -> Option<StudioSimulationAction> {
        self.take_simulation_request().map(|request| match request {
            StudioSimulationRequest::Start(entity) => StudioSimulationAction::Start(vec![entity]),
            StudioSimulationRequest::Stop => StudioSimulationAction::Stop,
        })
    }

    /// Takes a role-aware preview action, treating bodies from older overlays as dynamic.
    fn take_preview_action(&mut self) -> Option<StudioPreviewAction> {
        self.take_simulation_action().map(|action| match action {
            StudioSimulationAction::Start(entities) => StudioPreviewAction::Start(
                entities
                    .into_iter()
                    .map(|entity| (entity, StudioBodyMotion::Dynamic))
                    .collect(),
            ),
            StudioSimulationAction::Stop => StudioPreviewAction::Stop,
        })
    }

    /// Takes a lift Start request. Use [`Self::take_preview_action`] for Stop.
    fn take_lift_request(&mut self) -> Option<StudioLiftRequest> {
        None
    }

    /// Supplies the coefficient for a live Dynamic prop when the preview starts.
    fn preview_restitution(&self, _world: &World, _entity: Entity) -> crate::Restitution {
        crate::Restitution::default()
    }

    /// Supplies the friction for a live Dynamic prop when the preview starts.
    fn preview_friction(&self, _world: &World, _entity: Entity) -> crate::Friction {
        crate::Friction::default()
    }

    /// Supplies the preview mass for a Dynamic prop with no authored mass.
    ///
    /// An authored scene mass takes precedence. If neither supplies a value, the
    /// scaled collider uses unit density.
    fn preview_mass(&self, _world: &World, _entity: Entity) -> Option<crate::PreviewMass> {
        None
    }

    /// Takes a clock control for the active preview. Start and Stop take precedence.
    fn take_preview_control(&mut self) -> Option<StudioPreviewControl> {
        None
    }

    /// Reports a transition into or out of the simulation preview.
    /// While active, overlays should keep authorship controls read-only.
    fn simulation_active(&mut self, _active: bool) {}

    /// Reports whether the active preview is paused, including a reset on Stop.
    fn simulation_paused(&mut self, _paused: bool) {}

    /// Reports a recoverable simulation failure.
    fn simulation_failed(&mut self, message: &str) {
        eprintln!("Studio simulation: {message}");
    }

    /// Takes a pending document operation before the next frame's edits and draw.
    fn take_scene_request(&mut self) -> Option<StudioSceneRequest> {
        None
    }

    /// Provides the project mount used to resolve imported model references on open.
    fn scene_project(&self) -> Option<&DirVfs> {
        None
    }

    /// Reports a project asset or GPU preparation failure while the current scene remains active.
    fn scene_asset_open_failed(&mut self, error: &str) {
        eprintln!("could not open studio assets: {error}");
    }

    /// Takes a project mount and relative GLB path for import before the next frame.
    fn take_glb_import(&mut self) -> Option<(Arc<DirVfs>, String)> {
        None
    }

    /// Takes a mounted textured glTF import request for the next frame.
    fn take_textured_import(&mut self) -> Option<(Arc<DirVfs>, String)> {
        None
    }

    /// Reports completion of a textured glTF placement.
    fn textured_import_finished(
        &mut self,
        _world: &mut World,
        _result: Result<Entity, Box<dyn std::error::Error>>,
    ) {
    }

    /// Receives a placement or recoverable import failure before editing the scene.
    fn glb_import_finished(
        &mut self,
        _world: &mut World,
        _result: Result<Entity, Box<dyn std::error::Error>>,
    ) {
    }

    /// Receives the result before editing the world again.
    ///
    /// A failed replacement keeps the live world. After a successful replacement,
    /// discard selections, edits, and other handles from the previous world.
    fn scene_request_finished(&mut self, _result: Result<StudioSceneResponse, StudioSceneError>) {}

    /// Supplies the view that matches the world's transforms at the start of `frame`.
    /// `None` means clicks must wait for a new presentation.
    fn presented_view(&mut self, _view: Option<StudioView>) {}

    /// Enables collider diagnostics for the current Studio frame.
    fn show_colliders(&self) -> bool {
        false
    }

    /// Adds collider lines using the camera and viewport about to be rendered.
    /// `active` contains the live group or `None` for the authored scene.
    fn append_colliders(
        &mut self,
        _view: StudioView,
        _world: &World,
        _active: Option<&[crate::StudioCollider]>,
        _ui: &mut UiFrame,
    ) {
    }

    /// Draws the editor and applies validated edits at the frame boundary.
    fn frame(&mut self, input: StudioInput<'_>, world: &mut World) -> StudioFrame;
}

#[cfg(test)]
mod simulation_action_tests {
    use super::*;

    struct LegacyOverlay(Option<StudioSimulationRequest>);

    impl StudioOverlay for LegacyOverlay {
        fn replace_surface(&mut self) {}

        fn take_simulation_request(&mut self) -> Option<StudioSimulationRequest> {
            self.0.take()
        }

        fn frame(&mut self, _: StudioInput<'_>, _: &mut World) -> StudioFrame {
            panic!("the simulation action adapter does not render a frame");
        }
    }

    #[test]
    fn existing_overlays_keep_starting_single_bodies_and_stopping() {
        let entity = World::new().spawn().unwrap();
        let mut overlay = LegacyOverlay(Some(StudioSimulationRequest::Start(entity)));
        assert_eq!(
            overlay.take_simulation_action(),
            Some(StudioSimulationAction::Start(vec![entity]))
        );
        assert_eq!(overlay.take_simulation_action(), None);
        overlay.0 = Some(StudioSimulationRequest::Stop);
        assert_eq!(
            overlay.take_simulation_action(),
            Some(StudioSimulationAction::Stop)
        );
    }

    #[test]
    fn preview_actions_adapt_existing_overlays_to_dynamic_roles() {
        let entity = World::new().spawn().unwrap();
        let mut overlay = LegacyOverlay(Some(StudioSimulationRequest::Start(entity)));
        assert_eq!(
            overlay.take_preview_action(),
            Some(StudioPreviewAction::Start(vec![(
                entity,
                StudioBodyMotion::Dynamic
            )]))
        );
        assert_eq!(overlay.take_preview_action(), None);
        overlay.0 = Some(StudioSimulationRequest::Stop);
        assert_eq!(
            overlay.take_preview_action(),
            Some(StudioPreviewAction::Stop)
        );
    }
}

/// Runs the studio scene with an editor overlay on a supported native platform.
pub fn run_studio(overlay: impl StudioOverlay + 'static) -> Result<(), Box<dyn std::error::Error>> {
    run_studio_window(overlay, false, StudioOptions::default())
}

/// Options for opening the Studio window.
#[derive(Clone)]
pub struct StudioOptions {
    /// Render the viewport through a fixed-exposure HDR intermediate. Off by default.
    pub hdr: bool,
    /// Light opaque glTF materials with Studio's built-in environment. On by default.
    pub ibl: bool,
    /// Blend distant surfaces toward the Studio horizon color. Off by default.
    pub fog: bool,
    /// Use 1024 and 2048 directional shadow cascades. Off by default.
    pub cascaded_shadows: bool,
    /// Override the single-map shadow reach in metres.
    pub shadow_distance: Option<f64>,
    /// Present immediately to measure uncapped frame intervals.
    pub immediate: bool,
    /// Write a fixed-camera timing trace and exit after the sample window.
    pub benchmark: Option<StudioBenchmark>,
}

impl Default for StudioOptions {
    fn default() -> Self {
        Self {
            hdr: false,
            ibl: true,
            fog: false,
            cascaded_shadows: false,
            shadow_distance: None,
            immediate: false,
            benchmark: None,
        }
    }
}

/// Options for a Studio benchmark with a saved startup scene.
#[derive(Clone)]
pub struct StudioBenchmark {
    /// File where the standard frame timing CSV is written.
    pub trace: std::path::PathBuf,
    /// Wait for the submission before presenting, for diagnostic runs.
    pub gpu_completion: bool,
}

/// Opens Studio with explicitly selected rendering options.
pub fn run_studio_with_options(
    overlay: impl StudioOverlay + 'static,
    options: StudioOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_studio_window(overlay, false, options)
}

/// Opens the neutral studio viewport in a 1440 × 900 reference drawable.
pub fn run_studio_layout_preview(
    overlay: impl StudioOverlay + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    run_studio_window(overlay, true, StudioOptions::default())
}

/// Opens the opt-in sphere physics fixture in the native Studio.
pub fn run_studio_sphere_demo(
    overlay: impl StudioOverlay + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    return crate::studio::launch_physics_demo(Box::new(overlay), false);
    #[cfg(not(target_os = "macos"))]
    run_studio(overlay)
}

/// Opens the opt-in capsule physics fixture in native Studio.
pub fn run_studio_capsule_demo(
    overlay: impl StudioOverlay + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    return crate::studio::launch_physics_demo(Box::new(overlay), true);
    #[cfg(not(target_os = "macos"))]
    run_studio(overlay)
}

fn run_studio_window(
    overlay: impl StudioOverlay + 'static,
    layout_preview: bool,
    options: StudioOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        crate::studio::launch_editor(Box::new(overlay), layout_preview, options)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (layout_preview, options);
        drop(overlay);
        Err(std::io::Error::other("The studio requires macOS with a Metal adapter").into())
    }
}
