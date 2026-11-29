use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use super::{BufferHandle, Gpu, GpuError};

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
}

struct Staging {
    buffer: wgpu::Buffer,
    mapped: Arc<AtomicU8>,
    fence: Option<wgpu::SubmissionIndex>,
}

impl Gpu {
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
        let extent = self
            .textures
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("texture"))?
            .size();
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
            let buffer = self
                .checked(|device| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("Mythraan upload staging"),
                        size: capacity,
                        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::MAP_WRITE,
                        mapped_at_creation: true,
                    })
                })
                .await?;
            self.uploads.staging = Some(Staging {
                buffer,
                mapped: Arc::new(AtomicU8::new(MAPPED)),
                fence: None,
            });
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
        staging.buffer.unmap();
        staging.mapped.store(PENDING, Ordering::Relaxed);
        let mapped = Arc::clone(&staging.mapped);
        encoder.map_buffer_on_submit(&staging.buffer, wgpu::MapMode::Write, .., move |result| {
            mapped.store(
                if result.is_ok() { MAPPED } else { FAILED },
                Ordering::Release,
            );
        });
        let fence = self.queue.submit([encoder.finish()]);
        staging.fence = Some(fence.clone());
        self.submissions.record(serial, fence);
        self.check_status()
    }
}

impl Uploads {
    fn staging(&self) -> Result<&Staging, GpuError> {
        self.staging.as_ref().ok_or(GpuError::InvalidDescriptor(
            "upload staging was not allocated",
        ))
    }
}
