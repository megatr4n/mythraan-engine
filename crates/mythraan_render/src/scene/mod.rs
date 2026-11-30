//! Renderable resources and per-frame instance data.

mod components;
mod instances;

pub use components::{Material, MaterialRef, Mesh, MeshRef, SceneResources};
pub use instances::{
    BatchKey, INSTANCE_BYTES, Instance, InstanceBatch, sort_instances, visit_batches,
};
