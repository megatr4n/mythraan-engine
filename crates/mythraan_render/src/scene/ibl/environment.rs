use std::time::Instant;

use mythraan_gpu::{
    BindGroupEntry, Binding, BindingKind, BindingLayout, BufferHandle, BufferKind, BufferUpload,
    ColorFormat, Gpu, GpuError, ResourceScope, SamplerHandle, ScopedResource, TextureHandle,
    TextureKind, Visibility,
};

use super::bake::{Bake, CUBE_EDGE, CUBE_MIPS, LUT_EDGE, studio_bake};

pub(crate) const SH_BYTES: usize = 9 * 16;

pub(crate) struct EnvironmentGpu {
    coefficients: BufferHandle,
    cube: TextureHandle,
    lut: TextureHandle,
    sampler: SamplerHandle,
    _ownership: ResourceScope,
}

impl EnvironmentGpu {
    pub(crate) async fn studio(gpu: &mut Gpu) -> Result<Self, GpuError> {
        let start = Instant::now();
        let bake = studio_bake();
        let bake_time = start.elapsed();
        let start = Instant::now();
        let environment = Self::upload(gpu, bake).await?;
        gpu.wait_idle()?;
        eprintln!(
            "studio_ibl_setup bake_ms={:.3} upload_ms={:.3}",
            bake_time.as_secs_f64() * 1000.0,
            start.elapsed().as_secs_f64() * 1000.0
        );
        Ok(environment)
    }

    pub(in crate::scene) async fn upload(gpu: &mut Gpu, bake: &Bake) -> Result<Self, GpuError> {
        let mut ownership = gpu.resource_scope()?;
        let cube = gpu
            .create_rgba8_cube(CUBE_EDGE as u32, CUBE_MIPS, &bake.cube)
            .await?;
        ownership.track(ScopedResource::Texture(cube.clone()));
        let lut = gpu
            .create_texture(
                [LUT_EDGE as u32; 2],
                ColorFormat::Rgba8,
                TextureKind::Sampled,
            )
            .await?;
        ownership.track(ScopedResource::Texture(lut.clone()));
        gpu.write_texture(&lut, &bake.lut).await?;
        let coefficients = gpu
            .create_buffer(SH_BYTES as u64, BufferKind::Uniform)
            .await?;
        ownership.track(ScopedResource::Buffer(coefficients.clone()));
        let mut bytes = [0; SH_BYTES];
        for (destination, coefficient) in bytes.as_chunks_mut::<16>().0.iter_mut().zip(bake.sh) {
            destination.copy_from_slice(&crate::cube_uniform::encode_vec4(
                coefficient.extend(0.0).to_array(),
            ));
        }
        gpu.write_buffers(&[BufferUpload {
            buffer: &coefficients,
            offset: 0,
            bytes: &bytes,
        }])
        .await?;
        let sampler = gpu.create_trilinear_sampler().await?;
        ownership.track(ScopedResource::Sampler(sampler.clone()));
        Ok(Self {
            coefficients,
            cube,
            lut,
            sampler,
            _ownership: ownership,
        })
    }

    pub(in crate::scene) fn layouts() -> [BindingLayout; 4] {
        let entry = |binding, kind| BindingLayout {
            binding,
            kind,
            visibility: Visibility::Graphics,
        };
        [
            entry(4, BindingKind::Uniform),
            entry(5, BindingKind::CubeTexture),
            entry(6, BindingKind::Texture),
            entry(7, BindingKind::Sampler),
        ]
    }

    pub(in crate::scene) fn entries(&self) -> [BindGroupEntry<'_>; 4] {
        [
            BindGroupEntry {
                binding: 4,
                resource: Binding::Buffer(&self.coefficients),
            },
            BindGroupEntry {
                binding: 5,
                resource: Binding::CubeTexture(&self.cube),
            },
            BindGroupEntry {
                binding: 6,
                resource: Binding::Texture(&self.lut),
            },
            BindGroupEntry {
                binding: 7,
                resource: Binding::Sampler(&self.sampler),
            },
        ]
    }
}
