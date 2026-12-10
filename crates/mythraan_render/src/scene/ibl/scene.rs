use std::sync::Arc;

use mythraan_gpu::{Gpu, GpuError};

use super::{SceneRenderer, ShadowMap};
use crate::scene::EnvironmentGpu;

impl SceneRenderer {
    pub(crate) async fn enable_ibl_shadows(
        &mut self,
        gpu: &mut Gpu,
        environment: Arc<EnvironmentGpu>,
        distance: f64,
    ) -> Result<(), GpuError> {
        if self.graph.is_some() || self.gpu_data.shadow.is_some() {
            return Err(GpuError::InvalidDescriptor(
                "choose Studio IBL before building shadow and viewport passes",
            ));
        }
        self.gpu_data.environment = Some(environment);
        if let Err(error) = self
            .configure_shadows(gpu, ShadowMap::Map2048, distance)
            .await
        {
            self.gpu_data.environment = None;
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "metal_tests.rs"]
mod tests;
