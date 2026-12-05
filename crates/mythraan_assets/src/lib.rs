#![forbid(unsafe_code)]

//! Import of source assets into engine-owned CPU data.

mod glb;

pub use glb::{GlbError, StaticMesh, StaticVertex, decode_static_glb};
