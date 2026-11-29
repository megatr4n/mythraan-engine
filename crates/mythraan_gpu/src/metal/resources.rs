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
    ///
    /// Polls for completion without waiting, so completed work can release
    /// retired resources even when no new submissions are made.
    pub fn destroy_buffer(&mut self, handle: &BufferHandle) -> Result<(), GpuError> {
        self.check_status()?;
        self.poll_submissions()?;
        self.check_status()?;
        if !self.buffers.retire(&handle.0, self.submissions.latest()) {
            return Err(GpuError::InvalidHandle("buffer"));
        }
        self.collect_retired();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        future::Future,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
        time::Duration,
    };

    use super::*;
    use crate::BufferUpload;

    #[test]
    #[ignore = "requires a native Metal adapter"]
    fn buffer_churn_drains_retirements_without_wait_idle() -> Result<(), GpuError> {
        block_on(async {
            let mut gpu = Gpu::open_headless().await?;
            let uploaded = gpu.create_buffer(4, BufferKind::Vertex).await?;
            gpu.write_buffers(&[BufferUpload {
                buffer: &uploaded,
                offset: 0,
                bytes: &[1, 2, 3, 4],
            }])
            .await?;

            // Let the backend finish without advancing the wrapper's completion frontier.
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(5)),
                })
                .map_err(|error| GpuError::Completion(error.to_string()))?;
            assert!(gpu.submissions.completed() < gpu.submissions.latest());
            // No further uploads, draws or wrapper waits.
            gpu.destroy_buffer(&uploaded)?;
            for _ in 0..32 {
                let buffer = gpu.create_buffer(4, BufferKind::Vertex).await?;
                gpu.destroy_buffer(&buffer)?;
            }
            assert_eq!(gpu.retired_resource_count(), 0);
            Ok(())
        })
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        struct ThreadWake(thread::Thread);

        impl Wake for ThreadWake {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }

        let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(output) => return output,
                Poll::Pending => thread::park(),
            }
        }
    }
}
