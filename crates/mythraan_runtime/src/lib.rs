#![forbid(unsafe_code)]

//! Application runtime for Mythraan programs.

mod frame_stats;
mod studio_edit;
mod studio_input;

pub use studio_edit::DeleteStudioProp;

pub use studio_input::{
    PixelRect, StudioCursor, StudioEvent, StudioFrame, StudioInput, StudioKey, StudioModifiers,
    StudioOverlay, StudioProp, StudioView, UiFrame, UiMesh, UiTextureUpdate, UiVertex, run_studio,
    run_studio_layout_preview,
};

#[cfg(target_os = "macos")]
mod studio;
#[cfg(target_os = "macos")]
pub use studio::run_walkthrough;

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
