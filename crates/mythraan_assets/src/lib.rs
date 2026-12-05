#![forbid(unsafe_code)]

//! Import of source assets into engine-owned CPU data.

mod glb;
mod source;

pub use glb::{GlbError, StaticMesh, StaticVertex, decode_static_glb};
pub use source::{GlbLoadError, load_static_glb};
