#![forbid(unsafe_code)]

//! Application runtime for Mythraan programs.

mod frame_stats;
mod studio_capsule;
mod studio_edit;
mod studio_input;
mod studio_scene;
mod studio_simulation;
mod studio_sphere_mesh;
mod studio_target;

pub use mythraan_physics::{Friction, PreviewMass, PreviewSurface, Restitution};
pub use studio_capsule::StudioCapsuleSize;
pub use studio_edit::{
    DeleteStudioProp, StudioPropSnapshot, studio_imported_bounds, studio_outliner,
};
pub use studio_scene::{
    STUDIO_CAPSULE_MESH_ID, STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, STUDIO_SPHERE_MESH_ID,
    StudioSceneError, StudioSceneRequest, StudioSceneResponse, studio_world_from_document,
};
pub use studio_simulation::{
    StudioCapsule, StudioCollider, StudioColliderRole, StudioSimulationUnavailable, StudioSphere,
    studio_can_simulate, validate_studio_body, validate_studio_collider,
    validate_studio_simulation,
};
pub use studio_target::StudioTarget;

pub use studio_input::{
    PixelRect, StudioBenchmark, StudioBodyMotion, StudioCursor, StudioEvent, StudioFrame,
    StudioInput, StudioKey, StudioLiftRequest, StudioModifiers, StudioOptions, StudioOverlay,
    StudioPreviewAction, StudioPreviewControl, StudioProp, StudioSimulationAction,
    StudioSimulationRequest, StudioView, UiFrame, UiMesh, UiTextureUpdate, UiVertex, run_studio,
    run_studio_capsule_demo, run_studio_layout_preview, run_studio_sphere_demo,
    run_studio_with_options,
};

#[cfg(target_os = "macos")]
mod studio;
#[cfg(target_os = "macos")]
pub use studio::{run_glb_preview, run_walkthrough};

pub use frame_stats::{FrameStats, FrameSummary};

#[cfg(target_os = "macos")]
mod window;
#[cfg(target_os = "macos")]
pub use window::{
    GridSettings, MeasurementOptions, WindowError, WindowSettings, run, run_cube, run_grid,
    run_lit_cube, run_measured, run_triangle,
};

#[cfg(all(target_os = "macos", feature = "shader-hot-reload"))]
pub use window::{run_cube_watched, run_lit_cube_watched, run_triangle_watched};
