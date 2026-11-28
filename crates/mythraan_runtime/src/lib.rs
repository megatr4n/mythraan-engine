#![forbid(unsafe_code)]

//! Application runtime for Mythraan programs.

mod frame_stats;

pub use frame_stats::{FrameStats, FrameSummary};

#[cfg(target_os = "macos")]
mod window;
#[cfg(target_os = "macos")]
pub use window::{WindowError, WindowSettings, run};
