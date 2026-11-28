use crate::slots::Key;

use super::{Gpu, GpuError};

/// Identifies a buffer owned by one GPU device.
///
/// Cloning a handle does not keep its buffer usable after retirement.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BufferHandle(pub(super) Key);

/// The role for which a buffer can be bound.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferKind {
    /// Vertex input.
    Vertex,
    /// Index input.
    Index,
    /// Read-only uniform data.
    Uniform,
    /// Shader storage.
    Storage,
    /// Indirect draw or dispatch arguments.
    Indirect,
}

impl Gpu {
    /// Creates a typed buffer with the given capacity in bytes.
    ///
    /// Indirect and storage buffers require the corresponding adapter
    /// capabilities. All buffers accept uploads through the device.
    pub async fn create_buffer(
        &mut self,
        size: u64,
        kind: BufferKind,
    ) -> Result<BufferHandle, GpuError> {
        if size == 0 || size > self.device.limits().max_buffer_size {
            return Err(GpuError::InvalidDescriptor(
                "buffer size outside device limits",
            ));
        }
        let usage = match kind {
            BufferKind::Vertex => wgpu::BufferUsages::VERTEX,
            BufferKind::Index => wgpu::BufferUsages::INDEX,
            BufferKind::Uniform => wgpu::BufferUsages::UNIFORM,
            BufferKind::Storage if self.capabilities().compute => wgpu::BufferUsages::STORAGE,
            BufferKind::Storage => return Err(GpuError::Unsupported("shader storage buffers")),
            BufferKind::Indirect if self.capabilities().indirect_draw => {
                wgpu::BufferUsages::INDIRECT
            }
            BufferKind::Indirect => return Err(GpuError::Unsupported("indirect buffers")),
        };
        let buffer = self
            .checked(|device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size,
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .await?;
        Ok(BufferHandle(self.buffers.insert(buffer)))
    }

    /// Invalidates a buffer handle immediately and defers its GPU release.
    pub fn destroy_buffer(&mut self, handle: &BufferHandle) -> Result<(), GpuError> {
        self.check_status()?;
        if !self.buffers.retire(&handle.0, self.submissions.latest()) {
            return Err(GpuError::InvalidHandle("buffer"));
        }
        self.buffers.collect(self.submissions.completed());
        Ok(())
    }
}
