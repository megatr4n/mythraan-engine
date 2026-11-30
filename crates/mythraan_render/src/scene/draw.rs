use std::{
    ops::Range,
    time::{Duration, Instant},
};

use mythraan_ecs::World;
use mythraan_gpu::{
    BindGroupHandle, BufferHandle, BufferUpload, ColorFormat, FrameStatus, FrameTiming, Gpu,
    GpuError, IndexedBatch, IndexedScene, Surface, TextureHandle,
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
};
use crate::graph::TextureUse;

/// Options for collecting and submitting a scene.
#[derive(Clone, Copy, Debug)]
pub struct SceneOptions {
    /// Omit instances fully outside the camera frustum.
    pub cull: bool,
    /// Upload only the changed range of a previously submitted instance table.
    pub partial_uploads: bool,
    /// Run the serialized GPU-completion diagnostic.
    pub measure_completion: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self {
            cull: true,
            partial_uploads: false,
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

    async fn ensure_capacity(&mut self, gpu: &mut Gpu, world: &World) -> Result<(), GpuError> {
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
            return Ok(());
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
        let buffer = gpu.create_graphics_storage_buffer(bytes as u64).await?;
        let group = match make_group(gpu, &self.gpu_data.object_layout, &buffer).await {
            Ok(group) => group,
            Err(error) => {
                gpu.destroy_buffer(&buffer)?;
                return Err(error);
            }
        };
        let previous = self.table.replace(ObjectTable {
            buffer,
            group,
            bytes,
        });
        self.submitted.clear();
        self.created = true;
        if let Some(old) = previous {
            gpu.destroy_bind_group(&old.group)?;
            gpu.destroy_buffer(&old.buffer)?;
        }
        if let Some(old) = self.graph.take() {
            gpu.destroy_depth_texture(&old.depth)?;
        }
        Ok(())
    }

    async fn prepare(
        &mut self,
        gpu: &mut Gpu,
        world: &World,
        extent: [u32; 2],
        camera: Camera,
        output: TextureUse,
        cull: bool,
    ) -> Result<([u8; GLOBAL_BYTES], ExtractionStats), GpuError> {
        self.ensure_capacity(gpu, world).await?;
        let table = self
            .table
            .as_ref()
            .ok_or(GpuError::InvalidDescriptor("missing scene table"))?;
        if !self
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
            self.rebuilt = true;
            self.created = true;
            if let Some(old) = self.graph.replace(graph) {
                gpu.destroy_depth_texture(&old.depth)?;
            }
        }
        let [width, height] = extent;
        let projection =
            reversed_perspective(60.0_f32.to_radians(), width as f32 / height as f32, 0.1)
                .ok_or(GpuError::InvalidDescriptor("invalid scene projection"))?;
        let view = camera.view();
        let frustum = if cull {
            Some(
                Frustum::from_infinite_reversed_view_projection(&(projection * view))
                    .ok_or(GpuError::InvalidDescriptor("invalid scene frustum"))?,
            )
        } else {
            None
        };
        let started = Instant::now();
        let mut stats = self
            .extraction
            .collect(world, &self.resources, frustum.as_ref())?;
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
            .prepare(
                gpu,
                world,
                extent,
                camera,
                TextureUse::PRESENT,
                options.cull,
            )
            .await?;
        let start = Instant::now();
        let bytes = self.extraction.bytes();
        let range = if options.partial_uploads {
            upload_range(bytes, &self.submitted)
        } else {
            0..bytes.len()
        };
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
            self.submitted.clear();
            if options.partial_uploads {
                self.submitted.extend_from_slice(self.extraction.bytes());
            }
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
        cull: bool,
    ) -> Result<(Vec<u8>, ExtractionStats), GpuError> {
        let (globals, stats) = self
            .prepare(gpu, world, extent, camera, TextureUse::COPY_SRC, cull)
            .await?;
        let packet = self.packet(&globals, 0..self.extraction.bytes().len(), stats.visible)?;
        let pixels = gpu.capture_indexed_scene_rgba8(target, packet).await?;
        self.submitted.clear();
        Ok((pixels, stats))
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

fn upload_range(current: &[u8], previous: &[u8]) -> Range<usize> {
    let current_rows = current.as_chunks::<INSTANCE_BYTES>().0.iter();
    let mut changed = current_rows
        .zip(previous.as_chunks::<INSTANCE_BYTES>().0)
        .enumerate()
        .filter(|(_, (current, old))| current != old)
        .map(|(index, _)| index);
    let first = changed.next().map(|index| index * INSTANCE_BYTES);
    let end = if current.len() > previous.len() {
        current.len()
    } else {
        changed.next_back().map_or_else(
            || first.map_or(0, |start| start + INSTANCE_BYTES),
            |index| (index + 1) * INSTANCE_BYTES,
        )
    };
    first.unwrap_or(previous.len().min(end))..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_upload_covers_modified_rows_and_growth() {
        let previous = [0u8; INSTANCE_BYTES * 5];
        let mut next = previous;
        assert!(upload_range(&next, &previous).is_empty());
        next[INSTANCE_BYTES + 6] = 1;
        next[INSTANCE_BYTES * 3 + 6] = 2;
        assert_eq!(
            upload_range(&next, &previous),
            INSTANCE_BYTES..INSTANCE_BYTES * 4
        );
        assert_eq!(
            upload_range(&next, &previous[..INSTANCE_BYTES]),
            INSTANCE_BYTES..next.len()
        );
        assert!(upload_range(&next[..INSTANCE_BYTES], &previous).is_empty());
        assert_eq!(upload_range(&next, &[]), 0..next.len());
    }
}
