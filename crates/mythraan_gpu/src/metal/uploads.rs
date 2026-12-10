use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use super::{BufferHandle, FRAMES_IN_FLIGHT, Gpu, GpuError};

const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// One aligned copy into a GPU buffer.
pub struct BufferUpload<'a> {
    /// Destination buffer.
    pub buffer: &'a BufferHandle,
    /// Byte offset, aligned to four bytes.
    pub offset: u64,
    /// Non-empty data with a length divisible by four.
    pub bytes: &'a [u8],
}

#[derive(Default)]
pub(super) struct Uploads {
    staging: Option<Staging>,
    frame_staging: Vec<Staging>,
}

pub(super) struct Staging {
    buffer: wgpu::Buffer,
    mapped: Arc<AtomicU8>,
    fence: Option<wgpu::SubmissionIndex>,
}

impl Gpu {
    /// Reserves reusable uniform upload space for each in-flight submission.
    ///
    /// Call during initialization. A subsequent request must fit within the
    /// original reservation. Indexed frames copy staged data before drawing.
    pub async fn reserve_frame_uploads(&mut self, capacity: u64) -> Result<(), GpuError> {
        self.check_status()?;
        if capacity == 0
            || capacity > self.device.limits().max_buffer_size
            || !capacity.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            return Err(GpuError::InvalidDescriptor("invalid frame upload capacity"));
        }
        if let Some(slot) = self.uploads.frame_staging.first() {
            return if slot.buffer.size() >= capacity {
                Ok(())
            } else {
                Err(GpuError::InvalidDescriptor(
                    "frame upload reservation is too small",
                ))
            };
        }
        self.grow_frame_uploads(capacity).await.map(|_| ())
    }

    /// Ensures room in each in-flight staging slot, waiting only on growth.
    pub async fn grow_frame_uploads(&mut self, capacity: u64) -> Result<bool, GpuError> {
        self.check_status()?;
        if capacity == 0
            || capacity > self.device.limits().max_buffer_size
            || !capacity.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            return Err(GpuError::InvalidDescriptor(
                "frame upload reservation exceeds device limits",
            ));
        }
        if self
            .uploads
            .frame_staging
            .first()
            .is_some_and(|slot| slot.buffer.size() >= capacity)
        {
            return Ok(false);
        }
        let mut slots = Vec::with_capacity(FRAMES_IN_FLIGHT);
        for _ in 0..FRAMES_IN_FLIGHT {
            slots.push(
                self.allocate_staging(capacity, "Mythraan frame staging")
                    .await?,
            );
        }
        if !self.uploads.frame_staging.is_empty() {
            self.wait_idle()?;
        }
        self.uploads.frame_staging = slots;
        Ok(true)
    }

    pub(super) fn stage_frame_uniform(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        serial: u64,
        upload: &BufferUpload<'_>,
    ) -> Result<&Staging, GpuError> {
        self.stage_frame_buffers(encoder, serial, &[(upload, wgpu::BufferUsages::UNIFORM)])
    }

    pub(super) fn stage_frame_buffers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        serial: u64,
        uploads: &[(&BufferUpload<'_>, wgpu::BufferUsages)],
    ) -> Result<&Staging, GpuError> {
        let index = (serial % FRAMES_IN_FLIGHT as u64) as usize;
        let slot = self
            .uploads
            .frame_staging
            .get(index)
            .ok_or(GpuError::InvalidDescriptor(
                "frame upload space was not reserved",
            ))?;
        if slot.mapped.load(Ordering::Acquire) != MAPPED {
            return Err(GpuError::Backend(
                "frame staging did not remap after its fence".into(),
            ));
        }
        let mut mapped = slot
            .buffer
            .get_mapped_range_mut(..)
            .map_err(|error| GpuError::Backend(error.to_string()))?;
        let mut cursor = 0;
        for &(upload, usage) in uploads {
            let destination = self.buffer(upload.buffer)?;
            let length = upload.bytes.len() as u64;
            let end = cursor + upload.bytes.len();
            if length == 0
                || end > mapped.len()
                || !length.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
                || !upload.offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
                || upload
                    .offset
                    .checked_add(length)
                    .is_none_or(|end| end > destination.size())
                || !destination.usage().contains(usage)
            {
                return Err(GpuError::InvalidDescriptor(
                    "frame upload outside bounds or alignment",
                ));
            }
            mapped.slice(cursor..end).copy_from_slice(upload.bytes);
            encoder.copy_buffer_to_buffer(
                &slot.buffer,
                cursor as u64,
                destination,
                upload.offset,
                length,
            );
            cursor = end;
        }
        drop(mapped);
        Ok(slot)
    }

    async fn allocate_staging(&self, size: u64, label: &str) -> Result<Staging, GpuError> {
        let buffer = self
            .checked(|device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::MAP_WRITE,
                    mapped_at_creation: true,
                })
            })
            .await?;
        Ok(Staging {
            buffer,
            mapped: Arc::new(AtomicU8::new(MAPPED)),
            fence: None,
        })
    }

    /// Uploads a batch through one reusable staging buffer and one submission.
    ///
    /// It grows the staging capacity on demand and may wait for the previous
    /// upload to remap it. The bytes can be reused after this call returns.
    pub async fn write_buffers(&mut self, uploads: &[BufferUpload<'_>]) -> Result<(), GpuError> {
        self.check_status()?;
        let mut size = 0u64;
        for upload in uploads {
            let buffer = self.buffer(upload.buffer)?;
            let len = upload.bytes.len() as u64;
            if len == 0
                || !len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
                || !upload.offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
                || upload
                    .offset
                    .checked_add(len)
                    .is_none_or(|end| end > buffer.size())
            {
                return Err(GpuError::InvalidDescriptor(
                    "unaligned or out-of-bounds buffer upload",
                ));
            }
            size = size
                .checked_add(len)
                .ok_or(GpuError::InvalidDescriptor("upload size overflow"))?;
        }
        if size == 0 {
            return self.check_status();
        }
        let (serial, mut encoder) = self.begin_upload(size).await?;
        let staging = self.uploads.staging()?;
        let mut mapped = staging
            .buffer
            .get_mapped_range_mut(..)
            .map_err(|error| GpuError::Backend(error.to_string()))?;
        let mut cursor = 0usize;
        for upload in uploads {
            let end = cursor
                .checked_add(upload.bytes.len())
                .filter(|end| *end <= mapped.len())
                .ok_or(GpuError::InvalidDescriptor("staging write out of bounds"))?;
            mapped.slice(cursor..end).copy_from_slice(upload.bytes);
            encoder.copy_buffer_to_buffer(
                &staging.buffer,
                cursor as u64,
                self.buffer(upload.buffer)?,
                upload.offset,
                upload.bytes.len() as u64,
            );
            cursor = end;
        }
        drop(mapped);
        self.finish_upload(serial, encoder)
    }

    /// Uploads all tightly packed pixels of a single-mip color texture.
    ///
    /// Channel order follows the texture's format. Staging adds the row
    /// alignment required by the backend.
    pub async fn write_texture(
        &mut self,
        handle: &super::TextureHandle,
        bytes: &[u8],
    ) -> Result<(), GpuError> {
        self.check_status()?;
        let texture = self
            .textures
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("texture"))?;
        if texture.cube.is_some() || !texture.usage().contains(wgpu::TextureUsages::COPY_DST) {
            return Err(GpuError::InvalidDescriptor(
                "texture does not accept uploads",
            ));
        }
        let extent = texture.size();
        let row = extent
            .width
            .checked_mul(4)
            .ok_or(GpuError::InvalidDescriptor("texture row size overflow"))?;
        let pitch = row
            .checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            .ok_or(GpuError::InvalidDescriptor("texture row pitch overflow"))?;
        let expected = u64::from(row) * u64::from(extent.height);
        if bytes.len() as u64 != expected {
            return Err(GpuError::InvalidDescriptor(
                "texture byte length does not match extent",
            ));
        }

        let size = u64::from(pitch) * u64::from(extent.height);
        let (serial, mut encoder) = self.begin_upload(size).await?;
        let staging = self.uploads.staging()?;
        let mut mapped = staging
            .buffer
            .get_mapped_range_mut(..)
            .map_err(|error| GpuError::Backend(error.to_string()))?;
        for (index, line) in bytes.chunks_exact(row as usize).enumerate() {
            let offset = index * pitch as usize;
            let end = offset + line.len();
            if end > mapped.len() {
                return Err(GpuError::InvalidDescriptor(
                    "staging texture write out of bounds",
                ));
            }
            mapped.slice(offset..end).copy_from_slice(line);
        }
        drop(mapped);
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(extent.height),
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture: self
                    .textures
                    .get(&handle.0)
                    .ok_or(GpuError::InvalidHandle("texture"))?,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            extent,
        );
        self.finish_upload(serial, encoder)
    }

    pub(super) fn buffer(&self, handle: &BufferHandle) -> Result<&wgpu::Buffer, GpuError> {
        self.buffers
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("buffer"))
    }

    async fn begin_upload(&mut self, size: u64) -> Result<(u64, wgpu::CommandEncoder), GpuError> {
        self.check_status()?;
        let maximum = self.device.limits().max_buffer_size;
        if size > maximum {
            return Err(GpuError::InvalidDescriptor(
                "upload exceeds maximum staging capacity",
            ));
        }
        if let Some(existing) = &self.uploads.staging
            && let Some(fence) = existing.fence.clone()
        {
            self.wait_for_submission(fence)?;
            if existing.mapped.load(Ordering::Acquire) != MAPPED {
                self.uploads.staging = None;
                return Err(GpuError::Backend("could not remap upload staging".into()));
            }
        }
        if self
            .uploads
            .staging
            .as_ref()
            .is_none_or(|current| current.buffer.size() < size)
        {
            let capacity = size
                .checked_next_power_of_two()
                .unwrap_or(maximum)
                .max(65_536)
                .min(maximum);
            self.uploads.staging = Some(
                self.allocate_staging(capacity, "Mythraan upload staging")
                    .await?,
            );
        }
        let serial = self.prepare_submission()?;
        Ok((
            serial,
            self.device.create_command_encoder(&Default::default()),
        ))
    }

    fn finish_upload(
        &mut self,
        serial: u64,
        encoder: wgpu::CommandEncoder,
    ) -> Result<(), GpuError> {
        let staging = self
            .uploads
            .staging
            .as_mut()
            .ok_or(GpuError::InvalidDescriptor(
                "upload staging was not allocated",
            ))?;
        staging.schedule_remap(&encoder);
        staging.before_submit();
        let fence = self.queue.submit([encoder.finish()]);
        staging.fence = Some(fence.clone());
        self.submissions.record(serial, fence);
        self.check_status()
    }
}

impl Staging {
    // Release the write mapping before submitting the copy.
    pub(super) fn before_submit(&self) {
        self.buffer.unmap();
        self.mapped.store(PENDING, Ordering::Relaxed);
    }

    pub(super) fn schedule_remap(&self, encoder: &wgpu::CommandEncoder) {
        let mapped = Arc::clone(&self.mapped);
        encoder.map_buffer_on_submit(&self.buffer, wgpu::MapMode::Write, .., move |result| {
            mapped.store(
                if result.is_ok() { MAPPED } else { FAILED },
                Ordering::Release,
            );
        });
    }
}

impl Uploads {
    fn staging(&self) -> Result<&Staging, GpuError> {
        self.staging.as_ref().ok_or(GpuError::InvalidDescriptor(
            "upload staging was not allocated",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BufferKind, model_test::adapter::block_on};

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn frame_staging_reuses_mappings_across_submissions() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let uniform = gpu.create_buffer(192, BufferKind::Uniform).await?;
            gpu.reserve_frame_uploads(192).await?;
            assert_eq!(gpu.uploads.frame_staging.len(), FRAMES_IN_FLIGHT);
            assert!(matches!(
                gpu.reserve_frame_uploads(196).await,
                Err(GpuError::InvalidDescriptor(_))
            ));
            for value in 0..8 {
                let serial = gpu.prepare_submission()?;
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                let staging = gpu.stage_frame_uniform(
                    &mut encoder,
                    serial,
                    &BufferUpload {
                        buffer: &uniform,
                        offset: 0,
                        bytes: &[value; 192],
                    },
                )?;
                staging.schedule_remap(&encoder);
                let commands = encoder.finish();
                gpu.check_status()?;
                staging.before_submit();
                let fence = gpu.queue.submit([commands]);
                gpu.submissions.record(serial, fence);
                gpu.check_status()?;
            }
            gpu.wait_idle()
        })
    }
}
