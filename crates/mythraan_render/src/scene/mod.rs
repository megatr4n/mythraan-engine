//! Renderable resources and per-frame instance data.

use mythraan_math::{camera::reversed_perspective, glam::Mat4};

mod components;
mod draw;
mod extract;
mod fog;
mod gpu_data;
mod graph;
mod hdr;
mod ibl;

pub(crate) use ibl::EnvironmentGpu;
mod instances;
#[cfg(test)]
mod material_tests;
mod shadow_resources;
mod upload;

pub use components::{Material, MaterialRef, Mesh, MeshRef, SceneResources};
pub use draw::model_upload::{ModelPart, ModelUploadError, ModelUploadStage, PbrModelPart};
pub use draw::{SceneFrameStats, SceneOptions, SceneRenderer, ShadowFilter, ShadowMap};
pub use extract::{ExtractionStats, SceneExtraction};
pub use instances::{
    BatchKey, INSTANCE_BYTES, Instance, InstanceBatch, sort_instances, visit_batches,
};

/// Returns the reversed-Z projection used to draw a scene in this pixel extent.
pub fn scene_projection([width, height]: [u32; 2]) -> Option<Mat4> {
    reversed_perspective(60.0_f32.to_radians(), width as f32 / height as f32, 0.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

    #[test]
    fn scene_projection_uses_the_viewport_extent_and_reversed_depth() {
        let wide = scene_projection([800, 400]).unwrap();
        let square = scene_projection([400, 400]).unwrap();
        assert_eq!(wide.x_axis.x * 2.0, square.x_axis.x);
        assert_eq!(wide.y_axis, square.y_axis);
        assert_eq!(wide.project_point3(Vec3::new(0.0, 0.0, -0.1)).z, 1.0);
        assert!(scene_projection([0, 400]).is_none());
        assert!(scene_projection([400, 0]).is_none());
    }
}
