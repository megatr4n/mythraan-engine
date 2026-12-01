use std::{
    ops::Range,
    time::{Duration, Instant},
};

use mythraan_ecs::World;
use mythraan_gpu::{
    BindGroupHandle, BufferHandle, BufferUpload, ColorFormat, FrameStatus, FrameTiming, Gpu,
    GpuError, IndexedBatch, IndexedScene, ResourceScope, ScopedResource, Surface, TextureHandle,
};
use mythraan_math::{
    camera::{Camera, reversed_perspective},
    frustum::Frustum,
    glam::Mat4,
};

use super::{
    ExtractionStats, INSTANCE_BYTES, SceneExtraction, SceneResources,
    gpu_data::{GLOBAL_BYTES, SceneGpu, make_group},
    graph::SceneGraph,
    upload::upload_range,
};
use crate::graph::TextureUse;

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

/// GPU state and reusable frame scratch for a caller-owned ECS scene.
pub struct SceneRenderer {
    resources: SceneResources,
    gpu_data: SceneGpu,
    color: ColorFormat,
    table: Option<ObjectTable>,
    graph: Option<SceneGraph>,
    extraction: SceneExtraction,
    batches: Vec<IndexedBatch>,
    submitted: Vec<u8>,
    rebuilt: bool,
    created: bool,
}

impl SceneRenderer {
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
        let gpu_data = SceneGpu::new(gpu, &resources, color).await?;
        Ok(Self {
            resources,
            gpu_data,
            color,
            table: None,
            graph: None,
            extraction: SceneExtraction::default(),
            batches: Vec::new(),
            submitted: Vec::new(),
            rebuilt: false,
            created: true,
        })
    }

    async fn prepare_capacity(
        &mut self,
        gpu: &mut Gpu,
        world: &World,
    ) -> Result<Option<ObjectTable>, GpuError> {
        let required = self.extraction.required_capacity(world).max(1);
        let bytes = required
            .checked_mul(INSTANCE_BYTES)
            .ok_or(GpuError::InvalidDescriptor(
                "scene instance capacity overflow",
            ))?;
        if self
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
            .try_reserve_exact(required.saturating_sub(self.batches.len()))
            .map_err(allocation_error)?;
        self.submitted
            .try_reserve_exact(bytes.saturating_sub(self.submitted.len()))
            .map_err(allocation_error)?;
        gpu.grow_frame_uploads((bytes + GLOBAL_BYTES) as u64)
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
        extent: [u32; 2],
        camera: Camera,
        output: TextureUse,
        options: SceneOptions,
    ) -> Result<([u8; GLOBAL_BYTES], ExtractionStats), GpuError> {
        gpu.check_resource_scope(&self.gpu_data.ownership)?;
        let [width, height] = extent;
        let projection =
            reversed_perspective(60.0_f32.to_radians(), width as f32 / height as f32, 0.1)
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
            || !self
                .graph
                .as_ref()
                .is_some_and(|graph| graph.size == extent && graph.output == output)
        {
            let graph = SceneGraph::new(
                gpu,
                &self.gpu_data,
                table.bytes as u64,
                extent,
                self.color,
                output,
            )?;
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
        let mut stats = self.extraction.collect(
            world,
            &self.resources,
            frustum.as_ref(),
            options.stable_instance_order || options.partial_uploads,
        )?;
        self.batches.clear();
        for batch in self.extraction.batches() {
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
        Ok((pack_globals(view, projection), stats))
    }

    fn packet<'a>(
        &'a self,
        globals: &'a [u8],
        upload: Range<usize>,
        count: usize,
    ) -> Result<IndexedScene<'a>, GpuError> {
        let graph = self
            .graph
            .as_ref()
            .ok_or(GpuError::InvalidDescriptor("missing scene graph"))?;
        let table = self
            .table
            .as_ref()
            .ok_or(GpuError::InvalidDescriptor("missing scene table"))?;
        let error = GpuError::InvalidDescriptor("invalid opaque scene pass");
        let mut scratch = [None];
        graph.plan.encode_into(
            &mut scratch,
            GpuError::InvalidDescriptor("scene requires one opaque pass"),
            |pass| {
                if pass.name != "instanced opaque scene" {
                    return Err(GpuError::InvalidDescriptor("invalid opaque scene pass"));
                }
                let instance_upload =
                    if upload.is_empty() {
                        None
                    } else {
                        Some(BufferUpload {
                            buffer: &table.buffer,
                            offset: upload.start as u64,
                            bytes: self.extraction.bytes().get(upload.clone()).ok_or(
                                GpuError::InvalidDescriptor("invalid instance upload range"),
                            )?,
                        })
                    };
                Ok(Some(IndexedScene {
                    pipeline: &self.gpu_data.pipeline,
                    frame: &self.gpu_data.frame,
                    objects: &table.group,
                    depth: &graph.depth,
                    clear: [0.040, 0.054, 0.070, 1.0],
                    frame_upload: BufferUpload {
                        buffer: &self.gpu_data.globals,
                        offset: 0,
                        bytes: globals,
                    },
                    instance_upload,
                    instance_count: u32::try_from(count)
                        .map_err(|_| GpuError::InvalidDescriptor("too many scene instances"))?,
                    batches: &self.batches,
                }))
            },
        )?;
        let [packet] = scratch;
        packet.ok_or(error)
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
        let (globals, extraction) = self
            .prepare(gpu, world, extent, camera, TextureUse::PRESENT, options)
            .await?;
        let start = Instant::now();
        let range = self.instance_upload_range(options.partial_uploads);
        let comparison = start.elapsed();
        let upload_bytes = range.len();
        let packet = self.packet(&globals, range, extraction.visible)?;
        let (status, timing, encoding) =
            gpu.draw_indexed_scene(surface, packet, options.measure_completion)?;
        let mut stats = SceneFrameStats {
            extraction,
            upload: comparison + encoding.upload,
            encode: encoding.encode,
            batches: self.batches.len(),
            instance_upload_bytes: upload_bytes,
            ..SceneFrameStats::default()
        };
        if matches!(status, FrameStatus::Presented | FrameStatus::Suboptimal) {
            let start = Instant::now();
            self.remember_upload(options.partial_uploads);
            stats.upload += start.elapsed();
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
            .prepare(gpu, world, extent, camera, TextureUse::COPY_SRC, options)
            .await?;
        let packet = self.packet(
            &globals,
            self.instance_upload_range(options.partial_uploads),
            stats.visible,
        )?;
        let pixels = gpu.capture_indexed_scene_rgba8(target, packet).await?;
        self.remember_upload(options.partial_uploads);
        Ok((pixels, stats))
    }

    fn instance_upload_range(&self, partial: bool) -> Range<usize> {
        let bytes = self.extraction.bytes();
        if partial {
            upload_range(bytes, &self.submitted)
        } else {
            0..bytes.len()
        }
    }

    fn remember_upload(&mut self, partial: bool) {
        self.submitted.clear();
        if partial {
            self.submitted.extend_from_slice(self.extraction.bytes());
        }
    }
}

fn allocation_error(_: std::collections::TryReserveError) -> GpuError {
    GpuError::InvalidDescriptor("scene scratch allocation failed")
}

fn pack_globals(view: Mat4, projection: Mat4) -> [u8; GLOBAL_BYTES] {
    let values = view
        .to_cols_array()
        .into_iter()
        .chain(projection.to_cols_array())
        .chain(crate::cube_lighting::light_uniforms().into_iter().flatten());
    let mut bytes = [0; GLOBAL_BYTES];
    for (output, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *output = value.to_le_bytes();
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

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
}
