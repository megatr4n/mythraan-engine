use std::sync::Arc;

use mythraan_gpu::{
    FrameStatus, FrameTiming, Gpu, GpuError, PixelRect, PresentMode, SceneOverlay, Surface,
    UiFrame, UiPainter, WindowHandle,
};

use mythraan_ecs::World;
use mythraan_math::camera::Camera;

use crate::scene::{
    EnvironmentGpu, MaterialRef, Mesh, MeshRef, ModelPart, ModelUploadError, PbrModelPart,
    SceneFrameStats, SceneOptions, SceneRenderer, SceneResources, ShadowMap,
};

use crate::{
    cube::{Cube, CubeMode},
    graph::TextureUse,
    triangle::Triangle,
};

/// Per-frame outcome from the window renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameOutcome {
    /// The frame was submitted and presented.
    Presented,
    /// The drawable needs a later retry.
    Deferred,
    /// A lost surface was recreated and configured.
    Recreated,
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use mythraan_gpu::{ColorFormat, UiMesh, UiTextureUpdate, UiVertex};

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn ui_pipeline_accepts_atlas_updates_and_rejects_released_atlases() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let mut painter = gpu
                .create_ui_painter(
                    ColorFormat::Rgba8Srgb,
                    include_str!("../shaders/editor_ui.wgsl"),
                )
                .await?;
            let mut frame = UiFrame {
                textures: vec![UiTextureUpdate {
                    texture: 0,
                    origin: None,
                    size: [2, 2],
                    pixels: vec![[255; 4]; 4],
                }],
                meshes: vec![UiMesh {
                    texture: 0,
                    clip: PixelRect {
                        origin: [0, 0],
                        size: [8, 8],
                    },
                    vertices: [[0.0, 0.0], [8.0, 0.0], [0.0, 8.0]]
                        .map(|position| UiVertex {
                            position,
                            uv: [0.0, 0.0],
                            color: [255; 4],
                        })
                        .into(),
                    indices: vec![0, 1, 2],
                }],
                release: vec![0],
            };
            painter.prepare(&gpu, &frame, [8, 8])?;
            frame.textures = vec![UiTextureUpdate {
                texture: 0,
                origin: Some([1, 1]),
                size: [1, 1],
                pixels: vec![[128; 4]],
            }];
            painter.prepare(&gpu, &frame, [8, 8])?;
            gpu.wait_idle()?;
            painter.release(&frame.release);
            frame.textures.clear();
            assert!(matches!(
                painter.prepare(&gpu, &frame, [8, 8]),
                Err(GpuError::InvalidDescriptor("invalid UI batch"))
            ));
            Ok(())
        })
    }
}

/// Renders to one window surface.
pub struct Renderer<W> {
    surface: Option<Surface>,
    gpu: Gpu,
    window: Arc<W>,
    size: [u32; 2],
    mode: PresentMode,
    triangle: Option<Triangle>,
    cube: Option<Cube>,
    environment: Option<Arc<EnvironmentGpu>>,
    #[cfg(feature = "shader-hot-reload")]
    shader_watch: Option<crate::shader_watch::ShaderWatch>,
}

impl<W: WindowHandle> Renderer<W> {
    /// Opens a renderer using a window's physical size.
    pub async fn new(window: Arc<W>, size: [u32; 2], mode: PresentMode) -> Result<Self, GpuError> {
        let (gpu, surface) = Gpu::open(Arc::clone(&window)).await?;
        let mut renderer = Self {
            surface: Some(surface),
            gpu,
            window,
            size: [0; 2],
            mode,
            triangle: None,
            cube: None,
            environment: None,
            #[cfg(feature = "shader-hot-reload")]
            shader_watch: None,
        };
        renderer.resize(size)?;
        Ok(renderer)
    }

    /// Opens a renderer that draws the verification triangle.
    ///
    /// A zero-sized drawable waits for the first nonzero resize before presenting.
    pub async fn new_triangle(
        window: Arc<W>,
        size: [u32; 2],
        mode: PresentMode,
    ) -> Result<Self, GpuError> {
        let mut renderer = Self::new(window, size, mode).await?;
        let surface = renderer
            .surface
            .as_ref()
            .ok_or(GpuError::UnconfiguredSurface)?;
        let format = renderer.gpu.surface_color_format(surface)?;
        renderer.triangle = Some(Triangle::new(&mut renderer.gpu, format).await?);
        Ok(renderer)
    }

    /// Opens a renderer with the indexed verification cube and reversed-Z depth.
    pub async fn new_cube(
        window: Arc<W>,
        size: [u32; 2],
        mode: PresentMode,
    ) -> Result<Self, GpuError> {
        Self::new_cube_mode(window, size, mode, CubeMode::Debug).await
    }

    /// Opens the indexed cube with a neutral material and one directional light.
    ///
    /// Returns an unsupported capability error if the surface lacks an sRGB format.
    pub async fn new_lit_cube(
        window: Arc<W>,
        size: [u32; 2],
        mode: PresentMode,
    ) -> Result<Self, GpuError> {
        Self::new_cube_mode(window, size, mode, CubeMode::Lit).await
    }

    async fn new_cube_mode(
        window: Arc<W>,
        size: [u32; 2],
        mode: PresentMode,
        cube_mode: CubeMode,
    ) -> Result<Self, GpuError> {
        let mut renderer = Self::new(window, [0; 2], mode).await?;
        let surface = renderer
            .surface
            .as_ref()
            .ok_or(GpuError::UnconfiguredSurface)?;
        let format = renderer.gpu.surface_color_format(surface)?;
        renderer.cube = Some(Cube::new(&mut renderer.gpu, format, false, cube_mode).await?);
        renderer.resize(size)?;
        Ok(renderer)
    }

    /// Applies camera-local right and forward movement and yaw/pitch in radians.
    ///
    /// Renderers without a cube have no camera to move.
    pub fn step_cube_camera(&mut self, movement: [f32; 2], look: [f32; 2], seconds: f32) {
        if let Some(cube) = &mut self.cube {
            cube.step_camera(movement, look, seconds);
        }
    }

    /// Replaces the triangle's shader while preserving all live handles.
    ///
    /// Errors keep the previous program active.
    pub async fn reload_triangle_shader(&mut self, source: &str) -> Result<(), GpuError> {
        let triangle = self
            .triangle
            .as_mut()
            .ok_or(GpuError::InvalidDescriptor("triangle is disabled"))?;
        triangle.reload(&mut self.gpu, source).await?;
        #[cfg(feature = "shader-hot-reload")]
        if let Some(watch) = &mut self.shader_watch {
            watch.clear_attempt();
        }
        Ok(())
    }

    /// Watches a directory for edits to `triangle.wgsl`.
    ///
    /// The current program remains active until a replacement succeeds.
    #[cfg(feature = "shader-hot-reload")]
    pub fn watch_triangle_shader(&mut self, directory: &std::path::Path) -> std::io::Result<()> {
        if self.triangle.is_none() {
            return Err(std::io::Error::other("triangle is disabled"));
        }
        self.shader_watch = Some(crate::shader_watch::ShaderWatch::new(
            directory,
            "triangle.wgsl",
        )?);
        Ok(())
    }

    /// Reads a changed shader through the renderer's virtual filesystem.
    #[cfg(feature = "shader-hot-reload")]
    pub fn poll_triangle_shader(&mut self) -> std::io::Result<Option<String>> {
        match (&mut self.shader_watch, &self.triangle) {
            (Some(watch), Some(triangle)) => watch.poll(triangle.active_source()),
            _ => Ok(None),
        }
    }

    /// Watches a directory for edits to the selected scene's shader.
    #[cfg(feature = "shader-hot-reload")]
    pub fn watch_scene_shader(&mut self, directory: &std::path::Path) -> std::io::Result<()> {
        let Some(cube) = &self.cube else {
            return self.watch_triangle_shader(directory);
        };
        self.shader_watch = Some(crate::shader_watch::ShaderWatch::new(
            directory,
            cube.mode.shader_file(),
        )?);
        Ok(())
    }

    /// Reads an edited shader for the current scene.
    #[cfg(feature = "shader-hot-reload")]
    pub fn poll_scene_shader(&mut self) -> std::io::Result<Option<String>> {
        match (&mut self.shader_watch, &self.cube) {
            (Some(watch), Some(cube)) => watch.poll(&cube.active_source),
            _ => self.poll_triangle_shader(),
        }
    }

    /// Reloads the current scene's shader, preserving the working pipeline on failure.
    #[cfg(feature = "shader-hot-reload")]
    pub async fn reload_scene_shader(&mut self, source: &str) -> Result<(), GpuError> {
        let Some(cube) = &mut self.cube else {
            return self.reload_triangle_shader(source).await;
        };
        cube.reload(&mut self.gpu, source).await?;
        if let Some(watch) = &mut self.shader_watch {
            watch.clear_attempt();
        }
        Ok(())
    }

    /// Reports the adapter and negotiated surface format for benchmark startup logs.
    pub fn adapter_report(&self) -> Result<String, GpuError> {
        self.gpu.adapter_report(self.surface.as_ref())
    }

    /// Updates the drawable size. A zero-sized drawable stops presenting.
    pub fn resize(&mut self, size: [u32; 2]) -> Result<(), GpuError> {
        if size == self.size {
            return Ok(());
        }
        let replacement = match &self.cube {
            Some(cube) => cube.prepare_graph(&mut self.gpu, size, TextureUse::PRESENT)?,
            None => None,
        };
        if let Err(error) = self.configure(size) {
            if let Some(graph) = replacement {
                let _ = self.gpu.destroy_depth_texture(&graph.depth);
            }
            return Err(error);
        }
        self.size = size;
        if let (Some(cube), Some(graph)) = (&mut self.cube, replacement)
            && let Some(old) = cube.graph.replace(graph)
        {
            self.gpu.destroy_depth_texture(&old.depth)?;
        }
        Ok(())
    }

    /// Uploads scene resources for drawing a caller-owned World to this window.
    pub async fn prepare_scene(
        &mut self,
        resources: SceneResources,
    ) -> Result<SceneRenderer, GpuError> {
        let surface = self.surface.as_ref().ok_or(GpuError::UnconfiguredSurface)?;
        let format = self.gpu.surface_color_format(surface)?;
        SceneRenderer::new(&mut self.gpu, resources, format).await
    }

    /// Uploads a scene that renders in linear HDR before mapping to the sRGB window.
    ///
    /// # Errors
    /// Returns an error if the window is unavailable or cannot use an sRGB output.
    pub async fn prepare_hdr_scene(
        &mut self,
        resources: SceneResources,
    ) -> Result<SceneRenderer, GpuError> {
        let surface = self.surface.as_ref().ok_or(GpuError::UnconfiguredSurface)?;
        let display = self.gpu.surface_color_format(surface)?;
        SceneRenderer::new_hdr(&mut self.gpu, resources, display).await
    }

    /// Adds one mesh to an active scene and updates its render graph.
    ///
    /// # Errors
    /// Returns an error if the upload or graph update fails. Other meshes remain usable.
    pub async fn register_scene_mesh(
        &mut self,
        scene: &mut SceneRenderer,
        mesh: Mesh,
    ) -> Result<MeshRef, GpuError> {
        scene.register_mesh(&mut self.gpu, mesh).await
    }

    /// Replaces an owned scene mesh in the same slot, or removes it with `None`.
    ///
    /// Replacing preserves the reference. Removal invalidates the reference.
    ///
    /// # Errors
    /// Returns an error for a stale reference, failed upload, or invalid graph.
    /// The active mesh and graph are preserved in those cases.
    pub async fn edit_scene_mesh(
        &mut self,
        scene: &mut SceneRenderer,
        reference: &MeshRef,
        mesh: Option<Mesh>,
    ) -> Result<(), GpuError> {
        scene.edit_mesh(&mut self.gpu, reference, mesh).await
    }

    /// Registers a decoded model in one batch on this renderer's device.
    ///
    /// Returns the mesh and material reference for each part in input order.
    ///
    /// # Errors
    /// Returns the failed upload stage and its cause. The previous scene
    /// catalog and graph remain active.
    pub async fn register_scene_model(
        &mut self,
        scene: &mut SceneRenderer,
        parts: Vec<ModelPart>,
    ) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError> {
        scene.register_model(&mut self.gpu, parts).await
    }

    /// Atomically registers an opaque glTF model with metallic-roughness materials.
    ///
    /// # Errors
    /// Reports the failed upload stage and preserves the active scene.
    pub async fn register_scene_pbr_model(
        &mut self,
        scene: &mut SceneRenderer,
        parts: Vec<PbrModelPart>,
    ) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError> {
        scene.register_pbr_model(&mut self.gpu, parts).await
    }

    /// Configures Studio's built-in IBL and directional shadows before the first frame.
    ///
    /// The environment is uploaded once per device and reused when projects reopen.
    /// Explicit selection returns an error if the adapter cannot support the resources.
    /// Keep directional shadows enabled for this Studio configuration.
    pub async fn enable_studio_ibl(
        &mut self,
        scene: &mut SceneRenderer,
        shadow_distance: f64,
    ) -> Result<(), GpuError> {
        let environment = match &self.environment {
            Some(environment) => Arc::clone(environment),
            None => {
                let environment = Arc::new(EnvironmentGpu::studio(&mut self.gpu).await?);
                self.environment = Some(Arc::clone(&environment));
                environment
            }
        };
        scene
            .enable_ibl_shadows(&mut self.gpu, environment, shadow_distance)
            .await
    }

    /// Enables two fixed directional shadow cascades in a Studio SDR scene.
    pub async fn enable_studio_shadow_cascades(
        &mut self,
        scene: &mut SceneRenderer,
    ) -> Result<(), GpuError> {
        scene.configure_shadow_cascades(&mut self.gpu).await
    }

    /// Enables directional shadows for a grid. A required mode reports unavailable hardware.
    /// Automatic selection keeps the unshadowed scene on devices lacking the format or sampler.
    pub async fn enable_scene_shadows(
        &mut self,
        scene: &mut SceneRenderer,
        distance: f64,
        required: bool,
    ) -> Result<bool, GpuError> {
        self.configure_scene_shadows(scene, ShadowMap::Map2048, distance, required)
            .await
    }

    /// Selects a map resolution or turns shadows off. Automatic selection can
    /// fall back when the device cannot open the requested map.
    pub async fn configure_scene_shadows(
        &mut self,
        scene: &mut SceneRenderer,
        map: ShadowMap,
        distance: f64,
        required: bool,
    ) -> Result<bool, GpuError> {
        let result = scene.configure_shadows(&mut self.gpu, map, distance).await;
        let opened = scene.handle_shadow_support(result, required)?;
        Ok(opened && map != ShadowMap::Off)
    }

    /// Enables the walkthrough's procedural environment on a shadowed editor scene.
    pub async fn enable_scene_editor_viewport(
        &mut self,
        scene: &mut SceneRenderer,
    ) -> Result<(), GpuError> {
        scene.enable_editor_viewport(&mut self.gpu, false).await
    }

    /// Enables the single-sampled neutral environment for the editor layout preview.
    pub async fn enable_scene_layout_preview(
        &mut self,
        scene: &mut SceneRenderer,
    ) -> Result<(), GpuError> {
        scene.enable_editor_layout_preview(&mut self.gpu).await
    }

    /// Enables the shadowed editor environment with four samples and a color
    /// resolve. Call before the first scene frame, after configuring shadows.
    pub async fn enable_scene_editor_viewport_msaa4(
        &mut self,
        scene: &mut SceneRenderer,
    ) -> Result<(), GpuError> {
        scene.enable_editor_viewport(&mut self.gpu, true).await
    }

    /// Collects and presents an instanced scene with CPU and GPU timing.
    pub async fn draw_scene_timed(
        &mut self,
        scene: &mut SceneRenderer,
        world: &World,
        camera: Camera,
        options: SceneOptions,
    ) -> Result<(FrameOutcome, Option<FrameTiming>, SceneFrameStats), GpuError> {
        if self.size.contains(&0) {
            return Ok((FrameOutcome::Deferred, None, SceneFrameStats::default()));
        }
        let Some(surface) = self.surface.as_mut() else {
            let (outcome, timing) = self.recreate_surface()?;
            return Ok((outcome, timing, SceneFrameStats::default()));
        };
        let (status, timing, stats) = scene
            .present(&mut self.gpu, surface, world, self.size, camera, options)
            .await?;
        let (outcome, timing) = self.finish_frame(status, timing)?;
        Ok((outcome, timing, stats))
    }

    /// Creates a painter for this window's single-sampled editor scene.
    pub async fn prepare_ui(&self) -> Result<UiPainter, GpuError> {
        let surface = self.surface.as_ref().ok_or(GpuError::UnconfiguredSurface)?;
        let format = self.gpu.surface_color_format(surface)?;
        self.gpu
            .create_ui_painter(format, include_str!("../shaders/editor_ui.wgsl"))
            .await
    }

    /// Creates the UI painter for the HDR mode's display pass.
    pub async fn prepare_display_ui(&self) -> Result<UiPainter, GpuError> {
        let surface = self.surface.as_ref().ok_or(GpuError::UnconfiguredSurface)?;
        let format = self.gpu.surface_color_format(surface)?;
        self.gpu
            .create_display_ui_painter(format, include_str!("../shaders/editor_ui.wgsl"))
            .await
    }

    /// Presents a scene within the center viewport and paints editor UI in the same pass.
    pub async fn draw_studio(
        &mut self,
        scene: &mut SceneRenderer,
        world: &World,
        camera: Camera,
        viewport: PixelRect,
        painter: &mut UiPainter,
        frame: &UiFrame,
    ) -> Result<FrameOutcome, GpuError> {
        self.draw_studio_timed(scene, world, camera, (viewport, painter, frame), false)
            .await
            .map(|(outcome, _, _)| outcome)
    }

    /// Presents Studio with detailed frame phases and optional serialized GPU completion timing.
    pub async fn draw_studio_timed(
        &mut self,
        scene: &mut SceneRenderer,
        world: &World,
        camera: Camera,
        (viewport, painter, frame): (PixelRect, &mut UiPainter, &UiFrame),
        measure_completion: bool,
    ) -> Result<(FrameOutcome, Option<FrameTiming>, Option<SceneFrameStats>), GpuError> {
        painter.prepare(&self.gpu, frame, self.size)?;
        let result = if !viewport.fits(self.size) {
            Ok((FrameOutcome::Deferred, None, None))
        } else if let Some(surface) = self.surface.as_mut() {
            let overlay = SceneOverlay { viewport, painter };
            match scene
                .present_inner(
                    &mut self.gpu,
                    surface,
                    world,
                    (self.size, Some(overlay)),
                    camera,
                    SceneOptions {
                        measure_completion,
                        ..SceneOptions::default()
                    },
                )
                .await
            {
                Ok((status, timing, stats)) => self
                    .finish_frame(status, timing)
                    .map(|(outcome, timing)| (outcome, timing, Some(stats))),
                Err(error) => Err(error),
            }
        } else {
            self.recreate_surface()
                .map(|(outcome, timing)| (outcome, timing, None))
        };
        painter.release(&frame.release);
        result
    }

    /// Clears and presents the next available frame.
    pub fn draw(&mut self, color: [f64; 4]) -> Result<FrameOutcome, GpuError> {
        self.draw_inner(color, false, false)
            .map(|(outcome, _)| outcome)
    }

    /// Clears and presents the next frame with timings for the GPU calls.
    ///
    /// Enable completion timing for a separate diagnostic because it waits
    /// for GPU execution before presentation.
    pub fn draw_timed(
        &mut self,
        color: [f64; 4],
        measure_completion: bool,
    ) -> Result<(FrameOutcome, Option<FrameTiming>), GpuError> {
        self.draw_inner(color, true, measure_completion)
    }

    fn draw_inner(
        &mut self,
        color: [f64; 4],
        timed: bool,
        measure_completion: bool,
    ) -> Result<(FrameOutcome, Option<FrameTiming>), GpuError> {
        if self.size.contains(&0) {
            return Ok((FrameOutcome::Deferred, None));
        }
        if let Some(surface) = self.surface.as_mut() {
            let (status, timing) = if let Some(cube) = &self.cube {
                cube.draw(&mut self.gpu, surface, measure_completion)?
            } else if let Some(triangle) = &self.triangle {
                let buffers = [triangle.vertex_buffer()];
                self.gpu.draw_surface(
                    surface,
                    color,
                    triangle.draw(&buffers),
                    measure_completion,
                )?
            } else if timed {
                self.gpu.clear_timed(surface, color, measure_completion)?
            } else {
                (self.gpu.clear(surface, color)?, None)
            };
            self.finish_frame(status, timing)
        } else {
            self.recreate_surface()
        }
    }

    fn finish_frame(
        &mut self,
        status: FrameStatus,
        timing: Option<FrameTiming>,
    ) -> Result<(FrameOutcome, Option<FrameTiming>), GpuError> {
        match status {
            FrameStatus::Presented => Ok((FrameOutcome::Presented, timing)),
            FrameStatus::Suboptimal => {
                self.configure(self.size)?;
                Ok((FrameOutcome::Presented, timing))
            }
            FrameStatus::Unavailable => Ok((FrameOutcome::Deferred, None)),
            FrameStatus::Outdated => {
                self.configure(self.size)?;
                Ok((FrameOutcome::Deferred, None))
            }
            FrameStatus::Lost => self.recreate_surface(),
        }
    }

    fn recreate_surface(&mut self) -> Result<(FrameOutcome, Option<FrameTiming>), GpuError> {
        drop(self.surface.take());
        let mut surface = self.gpu.create_surface(Arc::clone(&self.window))?;
        self.gpu.configure(&mut surface, self.size, self.mode)?;
        self.surface = Some(surface);
        Ok((FrameOutcome::Recreated, None))
    }

    fn configure(&mut self, size: [u32; 2]) -> Result<(), GpuError> {
        if let Some(surface) = self.surface.as_mut().filter(|_| !size.contains(&0)) {
            self.gpu.configure(surface, size, self.mode)?;
        }
        Ok(())
    }
}
