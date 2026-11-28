#![forbid(unsafe_code)]
#![cfg(feature = "metal")]

use std::{
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

use mythraan_gpu::{BufferKind, BufferUpload, ColorFormat, Gpu, GpuError, Sampling, TextureKind};

#[test]
#[ignore = "requires a native Metal adapter"]
fn creates_uploads_reuses_and_retires_resources() -> Result<(), GpuError> {
    block_on(async {
        let mut gpu = Gpu::open_headless().await?;
        let buffer = gpu.create_buffer(16, BufferKind::Vertex).await?;
        let texture = gpu
            .create_texture([3, 2], ColorFormat::Rgba8, TextureKind::Sampled)
            .await?;
        let sampler = gpu.create_sampler(Sampling::Linear).await?;
        for bytes in [[1; 16], [2; 16]] {
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &bytes,
            }])
            .await?;
        }
        gpu.write_texture(&texture, &[255; 24]).await?;
        assert!(matches!(
            gpu.write_texture(&texture, &[0; 4]).await,
            Err(GpuError::InvalidDescriptor(_))
        ));
        gpu.destroy_buffer(&buffer)?;
        assert!(matches!(
            gpu.write_buffers(&[BufferUpload {
                buffer: &buffer,
                offset: 0,
                bytes: &[0; 4]
            }])
            .await,
            Err(GpuError::InvalidHandle("buffer"))
        ));
        gpu.destroy_texture(&texture)?;
        gpu.destroy_sampler(&sampler)?;
        gpu.wait_idle()
    })
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWake(std::thread::Thread);
    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}
