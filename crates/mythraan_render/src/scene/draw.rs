use std::{
    ops::Range,
    time::{Duration, Instant},
};

use mythraan_ecs::World;
use mythraan_gpu::{
    BindGroupHandle, BufferHandle, BufferUpload, ColorFormat, FrameStatus, FrameTiming, Gpu,
    GpuError, IndexedBatch, IndexedScene, RenderPipelineHandle, ResourceScope, ScopedResource,
    Surface, TextureHandle,
};
use mythraan_math::{
    camera::Camera,
    frustum::Frustum,
    glam::{Mat4, Vec3},
};

use super::shadow_resources::{LIGHT_BYTES, ShadowResources, ViewportPalette};
use super::{
    ExtractionStats, INSTANCE_BYTES, Mesh, MeshRef, SceneExtraction, SceneResources,
    gpu_data::{GLOBAL_BYTES, GpuMesh, SceneGpu, make_group},
    graph::SceneGraph,
    scene_projection,
    upload::upload_range,
};
use crate::{graph::TextureUse, shadow::ShadowFit};
use mythraan_gpu::{SceneOverlay, ScenePasses, SceneTarget, ShadowPass};

#[path = "ibl/scene.rs"]
mod ibl;
pub(super) mod model_upload;

const NORMAL_OFFSET_LIMIT_TEXELS: f32 = 2.5;

/// Directional shadow map selection for a scene.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ShadowMap {
    /// Use the unshadowed scene.
    Off,
    /// Render into a 1024 × 1024 depth map.
    Map1024,
    /// Render into a 2048 × 2048 depth map.
    #[default]
    Map2048,
}

impl ShadowMap {
    /// Returns the shadow map edge in texels, or no extent when shadows are off.
    pub const fn resolution(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Map1024 => Some(1024),
            Self::Map2048 => Some(2048),
        }
    }
}

/// Directional shadow visibility filter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShadowFilter {
    /// One nearest comparison for a hard edge.
    Hard,
    /// Average nine nearest comparisons over a 3 by 3 kernel.
    Pcf,
}

/// Options for collecting and submitting a scene.
#[derive(Clone, Copy, Debug)]
pub struct SceneOptions {
    /// Omit instances fully outside the camera frustum.
    pub cull: bool,
    /// Enables experimental partial uploads. Full uploads are the default.
    #[doc(hidden)]
    pub partial_uploads: bool,
    /// Keep deterministic entity order within batches for bytewise comparisons.
    pub stable_instance_order: bool,
    /// Run the serialized GPU-completion diagnostic.
    pub measure_completion: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self {
            cull: true,
            partial_uploads: false,
            stable_instance_order: false,
            measure_completion: false,
        }
    }
}

/// CPU work, upload counts, and setup activity for an ECS scene frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct SceneFrameStats {
    /// ECS extraction, culling, sorting and packing time.
    pub extraction: ExtractionStats,
    /// Preparation of the upload range and CPU staging writes.
    pub upload: Duration,
    /// Time encoding upload copies and draw commands.
    pub encode: Duration,
    /// Instance bytes transferred to GPU storage.
    pub instance_upload_bytes: usize,
    /// Number of instanced draws submitted.
    pub batches: usize,
    /// CPU time encoding the shadow writer.
    pub shadow_encode: Duration,
    /// CPU time encoding the far shadow pass.
    pub far_shadow_encode: Duration,
    /// Empty submission and shadow-only completion interval from optional serialized replay.
    pub shadow_completion: Option<[Duration; 2]>,
    /// Mesh groups submitted to the shadow writer.
    pub shadow_draws: usize,
    /// A new plan has been compiled since the previous presented frame.
    pub plan_rebuilt: bool,
    /// Persistent render resources were created since the previous presented frame.
    pub resources_created: bool,
}

struct ObjectTable {
    buffer: BufferHandle,
    group: BindGroupHandle,
    bytes: usize,
    _ownership: ResourceScope,
}

struct ShadowFallback {
    reported: bool,
}

impl ShadowFallback {
    fn new() -> Self {
        Self { reported: false }
    }

    fn handle(
        &mut self,
        result: Result<(), GpuError>,
        required: bool,
        mut report: impl FnMut(&'static str),
    ) -> Result<bool, GpuError> {
        match result {
            Ok(()) => Ok(true),
            Err(GpuError::Unsupported(reason)) if !required => {
                if !std::mem::replace(&mut self.reported, true) {
                    report(reason);
                }
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }
}

/// GPU state and reusable frame scratch for a caller-owned ECS scene.
pub struct SceneRenderer {
    resources: SceneResources,
    gpu_data: SceneGpu,
    color: ColorFormat,
    table: Option<ObjectTable>,
    graph: Option<SceneGraph>,
    extraction: SceneExtraction,
    batches: Vec<IndexedBatch>,
    camera_batches: usize,
    near_batch_end: usize,
    shadow_distance: f64,
    shadow_fallback: ShadowFallback,
    light_bytes: [[u8; LIGHT_BYTES]; 2],
    lighting: [[f32; 4]; 2],
    editor_grid: bool,
    distance_fog: bool,
    log_fit: bool,
    replay_shadow: bool,
    filter: ShadowFilter,
    normal_offset: f32,
    submitted: Vec<u8>,
    #[cfg(test)]
    check_readback: fn() -> Result<(), GpuError>,
    rebuilt: bool,
    created: bool,
}

impl SceneRenderer {
    /// Enables the built-in distance fog for the scene color and Studio ground.
    ///
    /// The flag is read on the next draw. Existing targets and pipelines are reused.
    pub fn set_distance_fog(&mut self, enabled: bool) {
        self.distance_fog = enabled;
    }

    /// Uploads the immutable scene catalog using the given color target format.
    pub async fn new(
        gpu: &mut Gpu,
        resources: SceneResources,
        color: ColorFormat,
    ) -> Result<Self, GpuError> {
        gpu.graphics_storage_limit()?;
        if !matches!(color, ColorFormat::Rgba8Srgb | ColorFormat::Bgra8Srgb) {
            return Err(GpuError::Unsupported(
                "sRGB color target for the instanced scene",
            ));
        }
        Self::new_with_color(gpu, resources, color, None).await
    }

    pub(crate) async fn new_hdr(
        gpu: &mut Gpu,
        resources: SceneResources,
        display: ColorFormat,
    ) -> Result<Self, GpuError> {
        super::hdr::check_display(display)?;
        gpu.graphics_storage_limit()?;
        Self::new_with_color(gpu, resources, ColorFormat::Rgba16Float, Some(display)).await
    }

    async fn new_with_color(
        gpu: &mut Gpu,
        resources: SceneResources,
        color: ColorFormat,
        display: Option<ColorFormat>,
    ) -> Result<Self, GpuError> {
        let mut gpu_data = SceneGpu::new(gpu, &resources, color).await?;
        gpu_data.hdr_display = display;
        Ok(Self {
            resources,
            gpu_data,
            color,
            table: None,
            graph: None,
            extraction: SceneExtraction::default(),
            batches: Vec::new(),
            camera_batches: 0,
            near_batch_end: 0,
            shadow_distance: 0.0,
            shadow_fallback: ShadowFallback::new(),
            light_bytes: [[0; LIGHT_BYTES]; 2],
            lighting: crate::cube_lighting::light_uniforms(),
            editor_grid: true,
            distance_fog: false,
            log_fit: false,
            replay_shadow: false,
            filter: ShadowFilter::Pcf,
            normal_offset: NORMAL_OFFSET_LIMIT_TEXELS,
            submitted: Vec::new(),
            #[cfg(test)]
            check_readback: || Ok(()),
            rebuilt: false,
            created: true,
        })
    }

    pub(crate) async fn register_mesh(
        &mut self,
        gpu: &mut Gpu,
        mesh: Mesh,
    ) -> Result<MeshRef, GpuError> {
        gpu.check_resource_scope(&self.gpu_data.ownership)?;
        let upload = GpuMesh::upload(gpu, &mesh).await?;
        let reference = self.resources.insert_mesh(mesh);
        let slot = reference.slot();
        let meshes = &mut self.gpu_data.meshes;
        if slot >= meshes.len() {
            meshes.resize_with(slot + 1, || None);
        }
        if let Some(entry) = meshes.get_mut(slot) {
            *entry = Some(upload);
        }
        if let Some((graph, table)) = self.graph.as_ref().zip(self.table.as_ref()) {
            match SceneGraph::new(
                gpu,
                &self.gpu_data,
                table.bytes as u64,
                graph.size,
                self.color,
                graph.output,
                self.gpu_data.shadow.as_ref(),
            )
            .await
            {
                Ok(replacement) => {
                    self.graph = Some(replacement);
                    self.rebuilt = true;
                }
                Err(error) => {
                    if let Some(entry) = self.gpu_data.meshes.get_mut(slot) {
                        *entry = None;
                    }
                    self.resources.remove_mesh(&reference);
                    return Err(error);
                }
            }
        }
        self.created = true;
        Ok(reference)
    }

    /// Enables a required 2048 × 2048 map at the given camera-space distance.
    pub async fn enable_shadows(&mut self, gpu: &mut Gpu, distance: f64) -> Result<(), GpuError> {
        self.configure_shadows(gpu, ShadowMap::Map2048, distance)
            .await
    }

    /// Selects shadows and their camera-space distance. The previous map stays
    /// active if allocation or validation of the replacement fails. On success
    /// the old resources are queued for release after their final submission.
    pub async fn configure_shadows(
        &mut self,
        gpu: &mut Gpu,
        map: ShadowMap,
        distance: f64,
    ) -> Result<(), GpuError> {
        self.configure_shadow_maps(gpu, map.resolution(), None, distance)
            .await
    }

    /// Selects the fixed 10 m split and 30 m range for an SDR scene.
    /// The entire replacement is validated before the previous state is retired.
    pub async fn configure_shadow_cascades(&mut self, gpu: &mut Gpu) -> Result<(), GpuError> {
        let [(_, _, near), (_, limit, far)] = crate::shadow::CASCADES;
        if self.gpu_data.hdr_display.is_some() {
            return Err(GpuError::Unsupported("cascades with an HDR scene"));
        }
        self.configure_shadow_maps(gpu, Some(near), Some(far), limit)
            .await
    }

    async fn configure_shadow_maps(
        &mut self,
        gpu: &mut Gpu,
        resolution: Option<u32>,
        far: Option<u32>,
        distance: f64,
    ) -> Result<(), GpuError> {
        gpu.check_resource_scope(&self.gpu_data.ownership)?;
        if resolution.is_none() && self.gpu_data.environment.is_some() {
            return Err(GpuError::InvalidDescriptor(
                "Studio IBL requires directional shadows",
            ));
        }
        if resolution.is_some()
            && (!distance.is_finite() || distance <= 0.1 || distance > f32::MAX as f64)
        {
            return Err(GpuError::InvalidDescriptor("invalid shadow distance"));
        }
        if self.gpu_data.shadow.as_ref().map(|active| {
            (
                active.resolution,
                active.far.as_ref().map(|far| far.resolution),
            )
        }) != resolution.map(|size| (size, far))
        {
            let mut replacement = match resolution {
                Some(size) => {
                    Some(ShadowResources::new(gpu, &self.gpu_data, self.color, size, far).await?)
                }
                None => None,
            };
            if let Some(viewport) = self
                .gpu_data
                .shadow
                .as_ref()
                .and_then(|shadow| shadow.viewport.as_ref())
                && let Some(shadow) = &mut replacement
            {
                shadow
                    .enable_viewport(
                        gpu,
                        self.color,
                        viewport.reader_msaa4.is_some(),
                        viewport.palette,
                    )
                    .await?;
            }
            let graph = match (&self.graph, &self.table) {
                (Some(graph), Some(table)) => Some(
                    SceneGraph::new(
                        gpu,
                        &self.gpu_data,
                        table.bytes as u64,
                        graph.size,
                        self.color,
                        graph.output,
                        replacement.as_ref(),
                    )
                    .await?,
                ),
                _ => None,
            };
            if let Some(table) = &self.table {
                // The existing instance table can fit both ranges while staging still
                // needs room for the additional light uniform.
                let maps = usize::from(resolution.is_some()) + usize::from(far.is_some());
                gpu.grow_frame_uploads((table.bytes + GLOBAL_BYTES + maps * LIGHT_BYTES) as u64)
                    .await?;
            }
            self.gpu_data.shadow = replacement;
            self.rebuilt |= graph.is_some();
            self.graph = graph;
            self.created = true;
        }
        self.shadow_distance = distance;
        self.log_fit = true;
        Ok(())
    }

    pub(crate) async fn enable_editor_viewport(
        &mut self,
        gpu: &mut Gpu,
        msaa4: bool,
    ) -> Result<(), GpuError> {
        self.enable_viewport(gpu, msaa4, ViewportPalette::Studio)
            .await
    }

    pub(crate) async fn enable_editor_layout_preview(
        &mut self,
        gpu: &mut Gpu,
    ) -> Result<(), GpuError> {
        self.enable_viewport(gpu, false, ViewportPalette::Neutral)
            .await?;
        self.lighting[0][3] = 0.27;
        self.lighting[1] = [1.0, 1.0, 1.0, 1.08];
        Ok(())
    }

    async fn enable_viewport(
        &mut self,
        gpu: &mut Gpu,
        msaa4: bool,
        palette: ViewportPalette,
    ) -> Result<(), GpuError> {
        gpu.check_resource_scope(&self.gpu_data.ownership)?;
        if msaa4 && self.gpu_data.hdr_display.is_some() {
            return Err(GpuError::Unsupported("4x MSAA with HDR Studio rendering"));
        }
        if msaa4 && self.graph.is_some() {
            return Err(GpuError::InvalidDescriptor(
                "enable 4x MSAA before the first scene frame",
            ));
        }
        self.gpu_data
            .shadow
            .as_mut()
            .ok_or(GpuError::InvalidDescriptor(
                "editor viewport requires directional shadows",
            ))?
            .enable_viewport(gpu, self.color, msaa4, palette)
            .await?;
        self.created = true;
        Ok(())
    }

    /// Toggles meter markings in the optional editor viewport.
    pub fn toggle_editor_grid(&mut self) {
        self.editor_grid = !self.editor_grid;
    }

    /// Sets the editor's warm daylight and softer ambient fill. The world-space
    /// vector points toward the same sun used for shading and shadow placement.
    pub fn set_editor_daylight(&mut self, toward_sun: Vec3) -> Result<(), GpuError> {
        let direction = toward_sun
            .try_normalize()
            .filter(|direction| direction.y > 0.0)
            .ok_or(GpuError::InvalidDescriptor("invalid editor sun direction"))?;
        self.lighting = [direction.extend(0.21).to_array(), [1.0, 0.95, 0.88, 1.16]];
        self.log_fit = true;
        Ok(())
    }

    pub(crate) fn handle_shadow_support(
        &mut self,
        result: Result<(), GpuError>,
        required: bool,
    ) -> Result<bool, GpuError> {
        self.shadow_fallback.handle(result, required, |reason| {
            eprintln!("directional shadows unavailable: {reason}");
        })
    }

    /// Selects the comparison kernel and a receiver normal offset from 0 to
    /// 2.5 world texels. Larger offsets can separate thin shadows from casters.
    pub fn set_shadow_filter(
        &mut self,
        filter: ShadowFilter,
        normal_offset: f32,
    ) -> Result<(), GpuError> {
        if !(0.0..=NORMAL_OFFSET_LIMIT_TEXELS).contains(&normal_offset) {
            return Err(GpuError::InvalidDescriptor(
                "shadow normal offset outside zero to 2.5 texels",
            ));
        }
        self.filter = filter;
        self.normal_offset = normal_offset;
        Ok(())
    }

    /// Enables separate empty and shadow-only completion samples after a presented frame.
    pub fn measure_shadow_replay(&mut self, enabled: bool) {
        self.replay_shadow = enabled;
    }

    async fn prepare_capacity(
        &mut self,
        gpu: &mut Gpu,
        world: &World,
    ) -> Result<Option<ObjectTable>, GpuError> {
        let required = self.extraction.required_capacity(world).max(1);
        let maps = self
            .gpu_data
            .shadow
            .as_ref()
            .map_or(0, |shadow| 1 + usize::from(shadow.far.is_some()));
        let entries = if maps != 0 {
            self.extraction.reserve_cascades(required, maps)?;
            required
                .checked_mul(1 + maps)
                .ok_or(GpuError::InvalidDescriptor(
                    "shadow instance capacity overflow",
                ))?
        } else {
            required
        };
        let bytes = entries
            .checked_mul(INSTANCE_BYTES)
            .ok_or(GpuError::InvalidDescriptor(
                "scene instance capacity overflow",
            ))?;
        if self.graph.is_some()
            && self
                .table
                .as_ref()
                .is_some_and(|table| table.bytes >= bytes)
        {
            return Ok(None);
        }
        if bytes as u64 > gpu.graphics_storage_limit()? {
            return Err(GpuError::InvalidDescriptor(
                "scene instance storage exceeds the device limit",
            ));
        }
        self.extraction.ensure_capacity(required)?;
        self.batches
            .try_reserve_exact(entries.saturating_sub(self.batches.len()))
            .map_err(allocation_error)?;
        self.submitted
            .try_reserve_exact(bytes.saturating_sub(self.submitted.len()))
            .map_err(allocation_error)?;
        gpu.grow_frame_uploads((bytes + GLOBAL_BYTES + maps * LIGHT_BYTES) as u64)
            .await?;
        let mut ownership = gpu.resource_scope()?;
        let buffer = gpu.create_graphics_storage_buffer(bytes as u64).await?;
        ownership.track(ScopedResource::Buffer(buffer.clone()));
        let group = make_group(gpu, &self.gpu_data.object_layout, &buffer).await?;
        ownership.track(ScopedResource::BindGroup(group.clone()));
        Ok(Some(ObjectTable {
            buffer,
            group,
            bytes,
            _ownership: ownership,
        }))
    }

    async fn prepare(
        &mut self,
        gpu: &mut Gpu,
        world: &World,
        (extent, view_size): ([u32; 2], [u32; 2]),
        camera: Camera,
        output: TextureUse,
        options: SceneOptions,
    ) -> Result<([u8; GLOBAL_BYTES], ExtractionStats), GpuError> {
        gpu.check_resource_scope(&self.gpu_data.ownership)?;
        let [width, height] = view_size;
        let projection = scene_projection(view_size)
            .ok_or(GpuError::InvalidDescriptor("invalid scene projection"))?;
        let view = camera.view();
        let frustum = if options.cull {
            Some(
                Frustum::from_infinite_reversed_view_projection(&(projection * view))
                    .ok_or(GpuError::InvalidDescriptor("invalid scene frustum"))?,
            )
        } else {
            None
        };
        let replacement = self.prepare_capacity(gpu, world).await?;
        let table = replacement
            .as_ref()
            .or(self.table.as_ref())
            .ok_or(GpuError::InvalidDescriptor("missing scene table"))?;
        if replacement.is_some()
            || !self.graph.as_ref().is_some_and(|graph| {
                graph.size == extent
                    && graph.output == output
                    && match (graph.hdr.as_ref(), self.gpu_data.hdr_display) {
                        (Some(hdr), Some(display)) => hdr.matches(display),
                        (None, None) => true,
                        _ => false,
                    }
            })
        {
            let graph = SceneGraph::new(
                gpu,
                &self.gpu_data,
                table.bytes as u64,
                extent,
                self.color,
                output,
                self.gpu_data.shadow.as_ref(),
            )
            .await?;
            if let Some(old) = &self.graph {
                gpu.destroy_depth_texture(&old.depth)?;
            }
            self.graph = Some(graph);
            self.rebuilt = true;
            self.created = true;
        }
        if let Some(table) = replacement {
            self.table = Some(table);
            self.submitted.clear();
        }
        let started = Instant::now();
        let stable = options.stable_instance_order || options.partial_uploads;
        let mut stats = if let Some(shadow) = &self.gpu_data.shadow {
            let fit_started = Instant::now();
            let [x, y, z, _] = self.lighting[0];
            let light = mythraan_math::glam::DVec3::new(x.into(), y.into(), z.into());
            let aspect = f64::from(width) / f64::from(height);
            let cascades = crate::shadow::CASCADES;
            let (intervals, count) = if shadow.far.is_some() {
                (cascades, 2)
            } else {
                (
                    [(0.1, self.shadow_distance, shadow.resolution), cascades[1]],
                    1,
                )
            };
            let fit = |(near, limit, size)| {
                ShadowFit::slice(camera, aspect, [near, limit], light, size)
                    .ok_or(GpuError::InvalidDescriptor("invalid shadow fit"))
            };
            let near = fit(intervals[0])?;
            let mut fits = [near, if count == 2 { fit(intervals[1])? } else { near }];
            let fit_elapsed = fit_started.elapsed();
            let mut stats = self.extraction.collect_cascades(
                world,
                &self.resources,
                frustum.as_ref(),
                stable,
                &mut fits[..count],
            )?;
            let projection_started = Instant::now();
            for (index, (fit, &(_, limit, resolution))) in
                fits[..count].iter().zip(&intervals).enumerate()
            {
                for (bytes, value) in self.light_bytes[index]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(fit.matrix().to_cols_array().into_iter().chain([
                        if self.filter == ShadowFilter::Pcf {
                            1.0 / resolution as f32
                        } else {
                            0.0
                        },
                        fit.texel as f32,
                        self.normal_offset,
                        limit as f32,
                    ]))
                {
                    *bytes = value.to_le_bytes();
                }
                if self.log_fit {
                    eprintln!(
                        "shadow_cascade={} shadow_radius_m={} shadow_half_width_m={} shadow_texel_m={} shadow_distance_m={} shadow_casters={} shadow_resolution={} shadow_filter={:?} shadow_normal_bias_texels={}",
                        index,
                        fit.radius,
                        fit.half_width,
                        fit.texel,
                        limit,
                        stats.cascade_casters[index],
                        resolution,
                        self.filter,
                        self.normal_offset
                    );
                }
            }
            self.log_fit = false;
            stats.shadow_collect += fit_elapsed + projection_started.elapsed();
            stats
        } else {
            self.extraction
                .collect(world, &self.resources, frustum.as_ref(), stable)?
        };
        self.batches.clear();
        self.camera_batches = self.extraction.batches().len();
        self.near_batch_end = self.camera_batches + self.extraction.shadow_batches().len();
        for batch in self
            .extraction
            .batches()
            .iter()
            .chain(self.extraction.shadow_batches())
            .chain(self.extraction.far_batches())
        {
            let mesh = self
                .gpu_data
                .meshes
                .get(batch.key.mesh)
                .and_then(Option::as_ref)
                .ok_or(GpuError::InvalidDescriptor(
                    "mesh is outside the compiled catalog",
                ))?;
            let material = self
                .gpu_data
                .materials
                .get(batch.key.material)
                .and_then(Option::as_ref)
                .ok_or(GpuError::InvalidDescriptor(
                    "material is outside the compiled catalog",
                ))?;
            self.batches.push(IndexedBatch {
                vertices: mesh.vertices.clone(),
                indices: mesh.indices.clone(),
                index_count: mesh.index_count,
                material: material.clone(),
                instances: batch.instances.clone(),
            });
        }
        stats.collect = started.elapsed();
        Ok((
            pack_globals(
                view,
                projection,
                self.lighting,
                camera.position(),
                self.distance_fog,
            ),
            stats,
        ))
    }

    fn draw_parts(&mut self) -> Result<(SceneDraw<'_>, &mut Vec<u8>), GpuError> {
        let draw = SceneDraw {
            graph: self
                .graph
                .as_ref()
                .ok_or(GpuError::InvalidDescriptor("missing scene graph"))?,
            table: self
                .table
                .as_ref()
                .ok_or(GpuError::InvalidDescriptor("missing scene table"))?,
            gpu_data: &self.gpu_data,
            extraction: &self.extraction,
            batches: &self.batches[..self.camera_batches],
            casters: [
                &self.batches[self.camera_batches..self.near_batch_end],
                &self.batches[self.near_batch_end..],
            ],
            light_bytes: &self.light_bytes,
            editor_grid: self.editor_grid,
        };
        Ok((draw, &mut self.submitted))
    }

    /// Collects and presents a scene with its current World and camera.
    pub async fn present(
        &mut self,
        gpu: &mut Gpu,
        surface: &mut Surface,
        world: &World,
        extent: [u32; 2],
        camera: Camera,
        options: SceneOptions,
    ) -> Result<(FrameStatus, Option<FrameTiming>, SceneFrameStats), GpuError> {
        self.present_inner(gpu, surface, world, (extent, None), camera, options)
            .await
    }

    pub(crate) async fn present_inner(
        &mut self,
        gpu: &mut Gpu,
        surface: &mut Surface,
        world: &World,
        (extent, overlay): ([u32; 2], Option<SceneOverlay<'_>>),
        camera: Camera,
        options: SceneOptions,
    ) -> Result<(FrameStatus, Option<FrameTiming>, SceneFrameStats), GpuError> {
        let view_size = overlay.as_ref().map_or(extent, |ui| ui.viewport.size);
        if self.gpu_data.hdr_display.is_some() {
            let display = gpu.surface_color_format(surface)?;
            super::hdr::check_display(display)?;
            self.gpu_data.hdr_display = Some(display);
        }
        let scene_extent = if self.gpu_data.hdr_display.is_some() {
            view_size
        } else {
            extent
        };
        let (globals, extraction) = self
            .prepare(
                gpu,
                world,
                (scene_extent, view_size),
                camera,
                TextureUse::PRESENT,
                options,
            )
            .await?;
        let replay = self.replay_shadow
            && self
                .gpu_data
                .shadow
                .as_ref()
                .is_some_and(|shadow| shadow.far.is_none());
        let (draw, snapshot) = self.draw_parts()?;
        let start = Instant::now();
        let range = draw.upload_range(options.partial_uploads, snapshot);
        let comparison = start.elapsed();
        let upload_bytes = range.len();
        let (packet, far) =
            draw.packet(&globals, range, extraction.visible + extraction.casters)?;
        let mut snapshot_time = Duration::ZERO;
        let on_submit = || {
            let start = Instant::now();
            draw.remember_upload(options.partial_uploads, snapshot);
            snapshot_time = start.elapsed();
        };
        let (status, timing, encoding) = if let Some(hdr) = &draw.graph.hdr {
            let viewport = overlay.as_ref().map_or(
                mythraan_gpu::PixelRect {
                    origin: [0; 2],
                    size: view_size,
                },
                |ui| ui.viewport,
            );
            gpu.draw_hdr_scene(
                surface,
                packet,
                draw.background(),
                (hdr.composite(viewport), overlay),
                options.measure_completion,
                on_submit,
            )?
        } else {
            gpu.draw_scene_with_cascades(
                surface,
                (packet, far),
                draw.target(),
                overlay,
                options.measure_completion,
                on_submit,
            )?
        };
        let shadow_completion = if replay
            && matches!(status, FrameStatus::Presented | FrameStatus::Suboptimal)
        {
            let replay = draw.packet(&globals, 0..0, extraction.visible + extraction.casters)?;
            Some(gpu.measure_shadow_pass(&replay.0)?)
        } else {
            None
        };
        let mut stats = SceneFrameStats {
            extraction,
            upload: comparison + encoding.upload + snapshot_time,
            encode: encoding.encode,
            shadow_completion,
            batches: self.camera_batches,
            shadow_draws: self.batches.len() - self.camera_batches,
            shadow_encode: encoding.shadow_encode + encoding.far_shadow_encode,
            far_shadow_encode: encoding.far_shadow_encode,
            instance_upload_bytes: upload_bytes,
            ..SceneFrameStats::default()
        };
        if matches!(status, FrameStatus::Presented | FrameStatus::Suboptimal) {
            stats.plan_rebuilt = std::mem::take(&mut self.rebuilt);
            stats.resources_created = std::mem::take(&mut self.created);
        }
        Ok((status, timing, stats))
    }

    /// Captures one opaque scene frame into a matching sRGB readback target.
    pub async fn capture(
        &mut self,
        gpu: &mut Gpu,
        target: &TextureHandle,
        world: &World,
        extent: [u32; 2],
        camera: Camera,
        options: SceneOptions,
    ) -> Result<(Vec<u8>, ExtractionStats), GpuError> {
        let (globals, stats) = self
            .prepare(
                gpu,
                world,
                (extent, extent),
                camera,
                TextureUse::COPY_SRC,
                options,
            )
            .await?;
        let (draw, snapshot) = self.draw_parts()?;
        let (packet, far) = draw.packet(
            &globals,
            draw.upload_range(options.partial_uploads, snapshot),
            stats.visible + stats.casters,
        )?;
        let pixels = if let Some(hdr) = &draw.graph.hdr {
            let viewport = mythraan_gpu::PixelRect {
                origin: [0; 2],
                size: extent,
            };
            gpu.capture_hdr_scene(
                target,
                packet,
                draw.background(),
                (hdr.composite(viewport), None),
                || draw.remember_upload(options.partial_uploads, snapshot),
            )
            .await?
        } else {
            gpu.capture_scene_with_cascades(target, (packet, far), draw.target(), || {
                draw.remember_upload(options.partial_uploads, snapshot);
            })
            .await?
        };
        #[cfg(test)]
        (self.check_readback)()?;
        Ok((pixels, stats))
    }
}

struct SceneDraw<'a> {
    graph: &'a SceneGraph,
    table: &'a ObjectTable,
    gpu_data: &'a SceneGpu,
    extraction: &'a SceneExtraction,
    batches: &'a [IndexedBatch],
    casters: [&'a [IndexedBatch]; 2],
    light_bytes: &'a [[u8; LIGHT_BYTES]; 2],
    editor_grid: bool,
}

impl SceneDraw<'_> {
    fn target(&self) -> SceneTarget<'_> {
        SceneTarget {
            multisampled_color: self.graph.multisampled_color.as_ref(),
            background: self.background(),
        }
    }

    fn background(&self) -> Option<&RenderPipelineHandle> {
        let viewport = self.gpu_data.shadow.as_ref()?.viewport.as_ref()?;
        Some(if self.editor_grid {
            &viewport.grid
        } else {
            &viewport.plain
        })
    }
    fn upload_range(&self, partial: bool, snapshot: &[u8]) -> Range<usize> {
        let bytes = self.extraction.bytes();
        if partial {
            upload_range(bytes, snapshot)
        } else {
            0..bytes.len()
        }
    }

    fn remember_upload(&self, partial: bool, snapshot: &mut Vec<u8>) {
        snapshot.clear();
        if partial {
            snapshot.extend_from_slice(self.extraction.bytes());
        }
    }

    fn packet<'a>(
        &'a self,
        globals: &'a [u8],
        upload: Range<usize>,
        count: usize,
    ) -> Result<(ScenePasses<'a>, Option<ShadowPass<'a>>), GpuError> {
        let error = GpuError::InvalidDescriptor("invalid opaque scene pass");
        let mut writers = [None, None];
        let mut main = None;
        self.graph.plan.visit(|_, pass| {
            if let Some(index) = super::graph::SHADOW_PASSES
                .iter()
                .position(|name| *name == pass.name)
            {
                let shadow = self
                    .gpu_data
                    .shadow
                    .as_ref()
                    .ok_or(GpuError::InvalidDescriptor("missing shadow resources"))?;
                let (map, uniform, group) = if index == 0 {
                    (&shadow.map, &shadow.uniform, &shadow.writer_group)
                } else {
                    let far = shadow
                        .far
                        .as_ref()
                        .ok_or(GpuError::InvalidDescriptor("missing far shadow resources"))?;
                    (&far.map, &far.uniform, &far.writer_group)
                };
                writers[index] = Some(ShadowPass {
                    pipeline: &shadow.writer,
                    map,
                    light: group,
                    empty: &shadow.empty,
                    upload: BufferUpload {
                        buffer: uniform,
                        offset: 0,
                        bytes: &self.light_bytes[index],
                    },
                    batches: self.casters[index],
                });
                return Ok(());
            }
            if pass.name == super::hdr::PASS && self.graph.hdr.is_some() && main.is_some() {
                return Ok(());
            }
            if pass.name != "instanced opaque scene"
                || writers[0].is_some() != self.gpu_data.shadow.is_some()
                || writers[1].is_some()
                    != self
                        .gpu_data
                        .shadow
                        .as_ref()
                        .is_some_and(|shadow| shadow.far.is_some())
            {
                return Err(GpuError::InvalidDescriptor("invalid scene pass order"));
            }
            let instance_upload = if upload.is_empty() {
                None
            } else {
                Some(BufferUpload {
                    buffer: &self.table.buffer,
                    offset: upload.start as u64,
                    bytes: self
                        .extraction
                        .bytes()
                        .get(upload.clone())
                        .ok_or(GpuError::InvalidDescriptor("invalid instance upload range"))?,
                })
            };
            main = Some(IndexedScene {
                pipeline: self
                    .gpu_data
                    .shadow
                    .as_ref()
                    .map_or(&self.gpu_data.pipeline, ShadowResources::opaque_pipeline),
                frame: self
                    .gpu_data
                    .shadow
                    .as_ref()
                    .map_or(&self.gpu_data.frame, |s| &s.reader_group),
                objects: &self.table.group,
                depth: &self.graph.depth,
                clear: [0.040, 0.054, 0.070, 1.0],
                frame_upload: BufferUpload {
                    buffer: &self.gpu_data.globals,
                    offset: 0,
                    bytes: globals,
                },
                instance_upload,
                instance_count: u32::try_from(count)
                    .map_err(|_| GpuError::InvalidDescriptor("too many scene instances"))?,
                batches: self.batches,
            });
            Ok(())
        })?;
        let [shadow, far] = writers;
        Ok((
            ScenePasses {
                shadow,
                main: main.ok_or(error)?,
            },
            far,
        ))
    }
}

fn allocation_error(_: std::collections::TryReserveError) -> GpuError {
    GpuError::InvalidDescriptor("scene scratch allocation failed")
}

fn pack_globals(
    view: Mat4,
    projection: Mat4,
    lighting: [[f32; 4]; 2],
    eye: Vec3,
    fog_enabled: bool,
) -> [u8; GLOBAL_BYTES] {
    let values = view
        .to_cols_array()
        .into_iter()
        .chain(projection.to_cols_array())
        .chain(lighting.into_iter().flatten())
        .chain(eye.extend(0.0).to_array())
        .chain(super::fog::uniform(fog_enabled));
    let mut bytes = [0; GLOBAL_BYTES];
    for (output, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *output = value.to_le_bytes();
    }
    bytes
}

#[cfg(test)]
#[test]
fn frame_uniform_packs_distance_fog_after_the_camera() {
    let view = Mat4::IDENTITY;
    let projection = Mat4::from_scale(Vec3::new(2.0, 3.0, 4.0));
    let lights = [[3.0, 2.0, 1.0, 0.25], [0.25, 0.5, 0.75, 1.0]];
    let eye = Vec3::new(1.0, 2.0, 3.0);
    let off = pack_globals(view, projection, lights, eye, false);
    let on = pack_globals(view, projection, lights, eye, true);
    let decode = |bytes: &[u8]| {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| f32::from_le_bytes(*word))
            .collect::<Vec<_>>()
    };
    assert_eq!(on.len(), 192);
    assert_eq!(&on[..176], &off[..176]);
    assert_eq!(
        decode(&on[..128]),
        [view.to_cols_array(), projection.to_cols_array()].concat()
    );
    assert_eq!(decode(&on[128..160]), lights.concat());
    assert_eq!(decode(&on[160..176]), [1.0, 2.0, 3.0, 0.0]);
    assert_eq!(decode(&on[176..]), [12.0, 1.0 / 20.0, 1.0, 0.0]);
    assert_eq!(&off[176..], &[0; 16]);
}

#[cfg(test)]
#[path = "fog_metal_tests.rs"]
mod fog_metal_tests;

#[cfg(test)]
#[path = "hdr/tests.rs"]
mod hdr_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn editor_resolve_survives_resize_and_retires_both_attachments() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let world = World::new();
            let camera = Camera::looking_at(Vec3::new(6., 5., 8.), Vec3::ZERO, 3.).unwrap();
            let options = SceneOptions::default();
            let format = ColorFormat::Rgba8Srgb;
            let mut scene = SceneRenderer::new(&mut gpu, SceneResources::default(), format).await?;
            scene.enable_shadows(&mut gpu, 16.).await?;
            scene.enable_editor_viewport(&mut gpu, true).await?;
            let mut live = None;
            for size in [[96, 64], [120, 72], [96, 64]] {
                let output = gpu.create_readback_target(size).await?;
                let (first, _) = scene
                    .capture(&mut gpu, &output, &world, size, camera, options)
                    .await?;
                let graph = scene.graph.as_ref().unwrap();
                let color = graph.multisampled_color.clone().unwrap();
                let depth = graph.depth.clone();
                assert_eq!(first.len(), (size[0] * size[1] * 4) as usize);
                assert!(first.chunks_exact(4).all(|pixel| pixel[3] == 255));
                let (again, _) = scene
                    .capture(&mut gpu, &output, &world, size, camera, options)
                    .await?;
                assert_eq!(first, again);
                let active = scene.graph.as_ref().unwrap();
                assert_eq!(active.multisampled_color.as_ref(), Some(&color));
                assert_eq!(active.depth, depth);
                gpu.destroy_texture(&output)?;
                gpu.wait_idle()?;
                let count = gpu.live_resource_count()?;
                assert_eq!(*live.get_or_insert(count), count);
            }
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn layout_preview_horizon_matches_the_srgb_swatch() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [160, 120];
            let target = gpu.create_readback_target(size).await?;
            let mut scene =
                SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                    .await?;
            scene.enable_shadows(&mut gpu, 16.0).await?;
            scene.enable_editor_layout_preview(&mut gpu).await?;
            let eye = Vec3::new(4.0, 3.0, 6.0);
            let camera = Camera::looking_at(eye, eye + Vec3::NEG_Z, 3.0).unwrap();
            let (pixels, _) = scene
                .capture(
                    &mut gpu,
                    &target,
                    &World::new(),
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            let texel = (59 * 160 + 80) * 4;
            let horizon = &pixels[texel..texel + 3];
            for (&actual, expected) in horizon.iter().zip([124, 132, 141]) {
                assert!(actual.abs_diff(expected) <= 2, "{horizon:?}");
            }
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn editor_viewport_anchors_rotating_axes_and_centers_sun_on_light() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [128; 2];
            let target = gpu.create_readback_target(size).await?;
            let world = World::new();
            let mut scene =
                SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                    .await?;
            scene.enable_shadows(&mut gpu, 16.0).await?;
            scene.enable_editor_viewport(&mut gpu, false).await?;
            let camera =
                Camera::looking_at(Vec3::new(6.0, 5.0, 8.0), Vec3::new(0.0, 0.75, 0.0), 3.0)
                    .unwrap();
            let options = SceneOptions::default();
            let (grid, _) = scene
                .capture(&mut gpu, &target, &world, size, camera, options)
                .await?;
            scene.toggle_editor_grid();
            let (plain, _) = scene
                .capture(&mut gpu, &target, &world, size, camera, options)
                .await?;
            let center = (size[1] / 2 * size[0] + size[0] / 2) as usize;
            let plane_start = (size[0] * size[1] / 2 * 4) as usize;
            let difference = plain[plane_start..]
                .chunks_exact(4)
                .zip(grid[plane_start..].chunks_exact(4))
                .filter(|(left, right)| left[0].abs_diff(right[0]) > 4)
                .count();
            assert!(difference > 100, "missing ground markings");
            let badge_pixels = |image: &[u8]| -> Vec<[u8; 4]> {
                image
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .enumerate()
                    .filter_map(|(index, pixel)| {
                        let x = index % 128;
                        let y = index / 128;
                        let offset =
                            (x as f32 + 0.5 - 40.0).powi(2) + (127.5 - y as f32 - 40.0).powi(2);
                        (offset < 20.0_f32.powi(2)).then_some(pixel)
                    })
                    .collect()
            };
            let badge = badge_pixels(&plain);
            assert_eq!(badge, badge_pixels(&grid), "G changed the axis indicator");
            for channel in 0..3 {
                assert!(
                    badge.iter().any(|pixel| {
                        pixel[channel] > 135
                            && pixel[channel].saturating_sub(pixel[(channel + 1) % 3]) > 32
                            && pixel[channel].saturating_sub(pixel[(channel + 2) % 3]) > 32
                    }),
                    "missing axis channel {channel} in the corner"
                );
            }
            let other_camera =
                Camera::looking_at(Vec3::new(8.0, 5.0, -6.0), Vec3::new(0.0, 0.75, 0.0), 3.0)
                    .unwrap();
            let (rotated, _) = scene
                .capture(&mut gpu, &target, &world, size, other_camera, options)
                .await?;
            let anchor = (73 * 128 + 25) * 4;
            assert_eq!(&plain[anchor..anchor + 4], &rotated[anchor..anchor + 4]);
            assert_ne!(badge, badge_pixels(&rotated), "axes did not rotate");
            scene.toggle_editor_grid();
            let (restored, _) = scene
                .capture(&mut gpu, &target, &world, size, camera, options)
                .await?;
            assert_eq!(grid, restored);
            let daylight = Vec3::new(8.0, 5.0, -1.0);
            scene.set_editor_daylight(daylight)?;
            assert!(scene.set_editor_daylight(Vec3::NEG_Y).is_err());
            let eye = Vec3::new(0.0, 1.65, 0.0);
            let toward_sun = Camera::looking_at(eye, eye + daylight, 3.0).unwrap();
            let (sky, _) = scene
                .capture(&mut gpu, &target, &world, size, toward_sun, options)
                .await?;
            assert!(sky[center * 4] >= 245 && sky[center * 4 + 1] >= 230);
            assert!(
                sky[center * 4] > sky[0].saturating_add(40),
                "sun does not contrast with the sky"
            );
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn shadow_resolution_replacement_retires_maps_and_preserves_active_on_error()
    -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [24; 2];
            let target = gpu.create_readback_target(size).await?;
            let baseline = gpu.live_resource_count()?;
            let world = World::new();
            let camera = Camera::looking_at(Vec3::Z, Vec3::ZERO, 1.0).unwrap();
            let mut scene =
                SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                    .await?;
            scene.enable_shadows(&mut gpu, 12.0).await?;
            scene
                .capture(
                    &mut gpu,
                    &target,
                    &world,
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            let initial_map = scene.gpu_data.shadow.as_ref().unwrap().map.clone();
            let shadow_count = gpu.live_resource_count()?;

            let error = scene
                .configure_shadows(&mut gpu, ShadowMap::Map1024, f64::NAN)
                .await;
            assert!(matches!(error, Err(GpuError::InvalidDescriptor(_))));
            assert_eq!(scene.gpu_data.shadow.as_ref().unwrap().map, initial_map);
            assert!(scene.graph.is_some());

            let mut previous = initial_map;
            for map in [ShadowMap::Map1024, ShadowMap::Map2048, ShadowMap::Map1024] {
                scene.configure_shadows(&mut gpu, map, 12.0).await?;
                let current = scene.gpu_data.shadow.as_ref().unwrap().map.clone();
                assert_ne!(current, previous);
                // Scoped GPU handles remain live until the next retirement sweep.
                assert!(gpu.live_resource_count()? > shadow_count);
                let (pixels, _) = scene
                    .capture(
                        &mut gpu,
                        &target,
                        &world,
                        size,
                        camera,
                        SceneOptions::default(),
                    )
                    .await?;
                assert_eq!(pixels.len(), 24 * 24 * 4);
                gpu.wait_idle()?;
                assert_eq!(gpu.live_resource_count()?, shadow_count);
                assert!(matches!(
                    gpu.destroy_depth_texture(&previous),
                    Err(GpuError::InvalidHandle(_))
                ));
                scene.configure_shadows(&mut gpu, map, 12.0).await?;
                assert_eq!(scene.gpu_data.shadow.as_ref().unwrap().map, current);
                previous = current;
            }
            scene
                .configure_shadows(&mut gpu, ShadowMap::Off, 0.0)
                .await?;
            let (pixels, _) = scene
                .capture(
                    &mut gpu,
                    &target,
                    &world,
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            assert_eq!(pixels.len(), 24 * 24 * 4);
            assert!(scene.gpu_data.shadow.is_none());
            drop(scene);
            gpu.wait_idle()?;
            assert_eq!(gpu.live_resource_count()?, baseline);
            assert_eq!(gpu.retired_resource_count()?, 0);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn failed_shadow_reconfiguration_preserves_active_map() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [24; 2];
            let target = gpu.create_readback_target(size).await?;
            let world = World::new();
            let camera = Camera::looking_at(Vec3::Z, Vec3::ZERO, 1.0).unwrap();
            let mut scene =
                SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                    .await?;
            scene.enable_shadows(&mut gpu, 12.0).await?;
            scene
                .capture(
                    &mut gpu,
                    &target,
                    &world,
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            let map = scene.gpu_data.shadow.as_ref().unwrap().map.clone();
            let error = scene.enable_shadows(&mut gpu, f64::NAN).await;
            assert!(matches!(error, Err(GpuError::InvalidDescriptor(_))));
            assert_eq!(scene.gpu_data.shadow.as_ref().unwrap().map, map);
            assert!(scene.graph.is_some());
            Ok(())
        })
    }

    #[test]
    fn automatic_shadow_fallback_reports_once_per_scene() {
        let unsupported = || Err(GpuError::Unsupported("comparison sampling"));
        let mut reasons = Vec::new();
        let mut report = |reason| reasons.push(reason);
        let mut first = ShadowFallback::new();
        let mut second = ShadowFallback::new();
        assert!(matches!(
            first.handle(unsupported(), true, &mut report),
            Err(GpuError::Unsupported(_))
        ));
        for _ in 0..2 {
            assert!(!first.handle(unsupported(), false, &mut report).unwrap());
        }
        assert!(!second.handle(unsupported(), false, &mut report).unwrap());
        assert_eq!(reasons, ["comparison sampling"; 2]);
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn shadow_scene_captures_each_capacity_transition() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [16; 2];
            let target = gpu.create_readback_target(size).await?;
            let camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 1.0).unwrap();
            let mut scene = None;
            let mut clear = None;
            let mut occupied = None;
            super::super::extract::shadow_growth_frames(|world, count, resources| {
                crate::golden::block_on(async {
                    if scene.is_none() {
                        let mut renderer = SceneRenderer::new(
                            &mut gpu,
                            std::mem::take(resources),
                            ColorFormat::Rgba8Srgb,
                        )
                        .await?;
                        renderer.enable_shadows(&mut gpu, 10.0).await?;
                        scene = Some(renderer);
                    }
                    let (pixels, stats) = scene
                        .as_mut()
                        .unwrap()
                        .capture(
                            &mut gpu,
                            &target,
                            world,
                            size,
                            camera,
                            SceneOptions::default(),
                        )
                        .await?;
                    assert_eq!(pixels.len(), 16 * 16 * 4);
                    assert_eq!((stats.visible, stats.casters), (count, count));
                    if count == 0 {
                        assert_eq!(&pixels, clear.get_or_insert_with(|| pixels.clone()));
                    } else {
                        // The cubes overlap exactly. Regardless of instance count,
                        // they draw the same pixels as the first non-empty frame.
                        assert_ne!(&pixels, clear.as_ref().unwrap());
                        assert_eq!(&pixels, occupied.get_or_insert_with(|| pixels.clone()));
                    }
                    Ok(())
                })
            })
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn dropping_scenes_retires_their_resources() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [16, 16];
            let target = gpu.create_readback_target(size).await?;
            let baseline = gpu.live_resource_count()?;
            let world = World::new();
            let camera = Camera::looking_at(Vec3::Z, Vec3::ZERO, 1.0).unwrap();
            for _ in 0..3 {
                let mut scene =
                    SceneRenderer::new(&mut gpu, SceneResources::default(), ColorFormat::Rgba8Srgb)
                        .await?;
                scene
                    .capture(
                        &mut gpu,
                        &target,
                        &world,
                        size,
                        camera,
                        SceneOptions::default(),
                    )
                    .await?;
                let globals = scene.gpu_data.globals.clone();
                drop(scene);
                gpu.wait_idle()?;
                assert_eq!(gpu.live_resource_count()?, baseline);
                assert!(matches!(
                    gpu.destroy_buffer(&globals),
                    Err(GpuError::InvalidHandle(_))
                ));
            }
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires two native Metal devices opened on the adapter"]
    fn failed_foreign_capture_preserves_graph() -> Result<(), GpuError> {
        crate::golden::block_on(async {
            let mut owner = Gpu::open_headless().await?;
            let mut foreign = Gpu::open_headless().await?;
            let small = owner.create_readback_target([32, 32]).await?;
            let large = owner.create_readback_target([64, 64]).await?;
            let wrong = foreign.create_readback_target([64, 64]).await?;
            let world = World::new();
            let camera = Camera::looking_at(Vec3::Z, Vec3::ZERO, 1.0).unwrap();
            let options = SceneOptions::default();
            let mut scene = SceneRenderer::new(
                &mut owner,
                SceneResources::default(),
                ColorFormat::Rgba8Srgb,
            )
            .await?;
            scene
                .capture(&mut owner, &small, &world, [32, 32], camera, options)
                .await?;
            assert!(matches!(
                scene
                    .capture(&mut foreign, &wrong, &world, [64, 64], camera, options)
                    .await,
                Err(GpuError::InvalidHandle(_))
            ));
            assert_eq!(scene.graph.as_ref().unwrap().size, [32, 32]);
            let (pixels, _) = scene
                .capture(&mut owner, &large, &world, [64, 64], camera, options)
                .await?;
            assert_eq!(pixels.len(), 64 * 64 * 4);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn partial_capture_recovers_after_a_submitted_frame_has_no_pixels() -> Result<(), GpuError> {
        use crate::scene::{Material, Mesh};
        use mythraan_math::transform::GlobalTransform;

        crate::golden::block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let size = [48, 48];
            let target = gpu.create_readback_target(size).await?;
            let mut resources = SceneResources::default();
            let mesh = resources.insert_mesh(Mesh::unit_cube());
            let material = resources.insert_material(Material { base: [1.0; 4] });
            let mut scene = SceneRenderer::new(&mut gpu, resources, ColorFormat::Rgba8Srgb).await?;
            let mut world = World::new();
            let cube = world.spawn().unwrap();
            world.insert(cube, mesh).unwrap();
            world.insert(cube, material).unwrap();
            world.insert(cube, GlobalTransform(Mat4::IDENTITY)).unwrap();
            let camera = Camera::looking_at(Vec3::Z * 3.0, Vec3::ZERO, 1.0).unwrap();
            let partial = SceneOptions {
                partial_uploads: true,
                ..SceneOptions::default()
            };
            let (original, _) = scene
                .capture(&mut gpu, &target, &world, size, camera, partial)
                .await?;
            *world.get_mut::<GlobalTransform>(cube).unwrap() =
                GlobalTransform(Mat4::from_translation(Vec3::X * 0.7));
            // Force an error at the readback boundary after the real Metal submit.
            scene.check_readback = || Err(GpuError::Completion("injected readback error".into()));
            assert!(matches!(
                scene
                    .capture(&mut gpu, &target, &world, size, camera, partial)
                    .await,
                Err(GpuError::Completion(_))
            ));
            scene.check_readback = || Ok(());
            *world.get_mut::<GlobalTransform>(cube).unwrap() = GlobalTransform(Mat4::IDENTITY);
            let (retry, _) = scene
                .capture(&mut gpu, &target, &world, size, camera, partial)
                .await?;
            let (full, _) = scene
                .capture(
                    &mut gpu,
                    &target,
                    &world,
                    size,
                    camera,
                    SceneOptions::default(),
                )
                .await?;
            assert!(
                retry == full && full == original,
                "upload snapshot lost a submitted update"
            );
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "draw/cascade_tests.rs"]
mod cascade_tests;
