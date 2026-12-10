use crate::{
    BindGroupLayoutHandle, BindingKind, BindingLayout, Visibility,
    bind_group_dependencies::{BindGroupDependencies, BoundResource},
    cache::LayoutKey,
    slots::Key,
};

use super::{BufferHandle, Gpu, GpuError, SamplerHandle, TextureHandle};

/// Identifies bindings for one shader group.
///
/// The original layout and every bound buffer, texture, and sampler must
/// remain live. Destroying any dependency makes the group unusable for new
/// draws and dispatches, even if its slot is reused. These dependencies are
/// checked when commands are encoded. If the surface has no drawable,
/// [`Gpu::draw_surface`] can return a frame status before that check. Destroy
/// the group to release its backend bindings after prior GPU work completes.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BindGroupHandle(pub(super) Key);

/// Resource bound to a shader binding.
#[derive(Clone, Copy, Debug)]
pub enum Binding<'a> {
    /// The entire buffer.
    Buffer(&'a BufferHandle),
    /// The texture's sole mip level and layer.
    Texture(&'a TextureHandle),
    /// A cubemap view spanning all its faces and mips.
    CubeTexture(&'a TextureHandle),
    /// A shader-readable depth attachment.
    DepthTexture(&'a super::DepthTextureHandle),
    /// A sampler.
    Sampler(&'a SamplerHandle),
}

/// Resource assigned to one binding number.
#[derive(Clone, Copy, Debug)]
pub struct BindGroupEntry<'a> {
    /// The WGSL binding number.
    pub binding: u32,
    /// Resource to expose at this binding.
    pub resource: Binding<'a>,
}

impl Binding<'_> {
    fn dependency(self) -> BoundResource {
        match self {
            Self::Buffer(handle) => BoundResource::Buffer(handle.0.clone()),
            Self::Texture(handle) | Self::CubeTexture(handle) => {
                BoundResource::Texture(handle.0.clone())
            }
            Self::DepthTexture(handle) => BoundResource::DepthTexture(handle.0.clone()),
            Self::Sampler(handle) => BoundResource::Sampler(handle.0.clone()),
        }
    }
}

pub(super) struct BindGroup {
    inner: wgpu::BindGroup,
    dependencies: BindGroupDependencies,
}

enum ResolvedBinding<'a> {
    Buffer(&'a wgpu::Buffer),
    Texture(wgpu::TextureView),
    Sampler(&'a wgpu::Sampler),
}

impl Gpu {
    /// Returns the shared layout for the given entries.
    ///
    /// Entry order does not change layout identity.
    pub async fn create_bind_group_layout(
        &mut self,
        entries: &[BindingLayout],
    ) -> Result<BindGroupLayoutHandle, GpuError> {
        self.build_bind_group_layout(entries, true).await
    }

    /// Creates a layout with exclusive ownership instead of sharing the layout cache.
    pub async fn create_uncached_bind_group_layout(
        &mut self,
        entries: &[BindingLayout],
    ) -> Result<BindGroupLayoutHandle, GpuError> {
        self.build_bind_group_layout(entries, false).await
    }

    async fn build_bind_group_layout(
        &mut self,
        entries: &[BindingLayout],
        cache: bool,
    ) -> Result<BindGroupLayoutHandle, GpuError> {
        self.check_status()?;
        if entries
            .iter()
            .any(|entry| entry.visibility == Visibility::Compute)
            && !self.capabilities()?.compute
        {
            return Err(GpuError::Unsupported("compute bindings"));
        }
        if entries.iter().any(|entry| {
            entry.visibility == Visibility::Graphics && entry.kind == BindingKind::StorageReadWrite
        }) && !self
            .device
            .features()
            .contains(wgpu::Features::VERTEX_WRITABLE_STORAGE)
        {
            return Err(GpuError::Unsupported(
                "graphics read/write storage bindings",
            ));
        }
        if entries.len() > self.device.limits().max_bindings_per_bind_group as usize {
            return Err(GpuError::InvalidDescriptor(
                "too many bindings in a bind group",
            ));
        }
        let key = LayoutKey::new(entries)
            .ok_or(GpuError::InvalidDescriptor("duplicate binding number"))?;
        if cache && let Some(handle) = self.layout_cache.get(&key) {
            self.check_handle_status()?;
            return Ok(handle.clone());
        }
        let entries: Vec<_> = key.entries().iter().map(backend_layout).collect();
        let layout = self
            .checked(|device| {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &entries,
                })
            })
            .await?;
        self.check_handle_status()?;
        let handle = BindGroupLayoutHandle(self.layouts.insert(layout));
        if cache {
            self.layout_cache.insert(key, handle.clone());
        }
        Ok(handle)
    }

    /// Creates bindings against an existing layout.
    ///
    /// A [`BindGroupHandle`] remains usable while its original layout and
    /// every bound resource are valid.
    pub async fn create_bind_group(
        &mut self,
        layout: &BindGroupLayoutHandle,
        entries: &[BindGroupEntry<'_>],
    ) -> Result<BindGroupHandle, GpuError> {
        self.check_status()?;
        let backend_layout = self.layout(layout)?;
        let bindings = entries
            .iter()
            .map(|entry| self.resolve_binding(entry.resource))
            .collect::<Result<Vec<_>, _>>()?;
        let backend_entries: Vec<_> = entries
            .iter()
            .zip(&bindings)
            .map(|(entry, resolved)| wgpu::BindGroupEntry {
                binding: entry.binding,
                resource: match resolved {
                    ResolvedBinding::Buffer(buffer) => buffer.as_entire_binding(),
                    ResolvedBinding::Texture(view) => wgpu::BindingResource::TextureView(view),
                    ResolvedBinding::Sampler(sampler) => wgpu::BindingResource::Sampler(sampler),
                },
            })
            .collect();
        let group = self
            .checked(|device| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: backend_layout,
                    entries: &backend_entries,
                })
            })
            .await?;
        let dependencies = BindGroupDependencies {
            layout: layout.0.clone(),
            resources: entries
                .iter()
                .map(|entry| entry.resource.dependency())
                .collect(),
        };
        self.check_handle_status()?;
        Ok(BindGroupHandle(self.bind_groups.insert(BindGroup {
            inner: group,
            dependencies,
        })))
    }

    /// Invalidates aliases of this cached layout and defers release.
    pub fn destroy_bind_group_layout(
        &mut self,
        handle: &BindGroupLayoutHandle,
    ) -> Result<(), GpuError> {
        self.check_status()?;
        if self
            .render_cache
            .entries()
            .any(|((desc, _), _)| desc.groups.contains(handle))
            || self
                .compute_cache
                .entries()
                .any(|(desc, _)| desc.groups.contains(handle))
        {
            return Err(GpuError::ResourceInUse("bind group layout"));
        }
        self.retire_resource(&handle.0, "bind group layout", |gpu| &mut gpu.layouts)?;
        self.layout_cache.remove_value(handle);
        Ok(())
    }

    /// Invalidates a bind group and releases its backend bindings after
    /// previously submitted work completes.
    pub fn destroy_bind_group(&mut self, handle: &BindGroupHandle) -> Result<(), GpuError> {
        self.retire_resource(&handle.0, "bind group", |gpu| &mut gpu.bind_groups)
    }

    pub(super) fn group_resources(
        &self,
        handle: &BindGroupHandle,
    ) -> Result<&[BoundResource], GpuError> {
        self.bind_group(handle)?;
        self.bind_groups
            .get(&handle.0)
            .map(|group| group.dependencies.resources.as_ref())
            .ok_or(GpuError::InvalidHandle("bind group"))
    }

    pub(super) fn bind_group(
        &self,
        handle: &BindGroupHandle,
    ) -> Result<&wgpu::BindGroup, GpuError> {
        let group = self
            .bind_groups
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("bind group"))?;
        group
            .dependencies
            .validate(
                &self.layouts,
                &self.buffers,
                &self.textures,
                &self.samplers,
                &self.depths,
            )
            .map_err(GpuError::InvalidHandle)?;
        Ok(&group.inner)
    }

    pub(super) fn layout(
        &self,
        handle: &BindGroupLayoutHandle,
    ) -> Result<&wgpu::BindGroupLayout, GpuError> {
        self.layouts
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle("bind group layout"))
    }

    fn resolve_binding(&self, binding: Binding<'_>) -> Result<ResolvedBinding<'_>, GpuError> {
        match binding {
            Binding::Buffer(handle) => self.buffer(handle).map(ResolvedBinding::Buffer),
            Binding::Texture(handle) | Binding::CubeTexture(handle) => {
                let texture = self
                    .textures
                    .get(&handle.0)
                    .ok_or(GpuError::InvalidHandle("texture"))?;
                match (binding, &texture.cube) {
                    (Binding::CubeTexture(_), Some(view)) => {
                        Ok(ResolvedBinding::Texture(view.clone()))
                    }
                    (Binding::Texture(_), None) => Ok(ResolvedBinding::Texture(
                        texture.create_view(&Default::default()),
                    )),
                    _ => Err(GpuError::InvalidDescriptor(
                        "texture dimensions do not match binding",
                    )),
                }
            }
            Binding::DepthTexture(handle) => {
                let view = self
                    .depths
                    .get(&handle.0)
                    .ok_or(GpuError::InvalidHandle("depth texture"))?;
                if !view
                    .texture()
                    .usage()
                    .contains(wgpu::TextureUsages::TEXTURE_BINDING)
                {
                    return Err(GpuError::InvalidDescriptor(
                        "depth texture lacks sampling usage",
                    ));
                }
                Ok(ResolvedBinding::Texture(view.clone()))
            }
            Binding::Sampler(handle) => self
                .samplers
                .get(&handle.0)
                .map(ResolvedBinding::Sampler)
                .ok_or(GpuError::InvalidHandle("sampler")),
        }
    }
}

fn backend_layout(entry: &BindingLayout) -> wgpu::BindGroupLayoutEntry {
    use wgpu::{BindingType as Kind, BufferBindingType as Buffer, ShaderStages};
    let ty = match entry.kind {
        BindingKind::Uniform => buffer_layout(Buffer::Uniform),
        BindingKind::StorageReadOnly => buffer_layout(Buffer::Storage { read_only: true }),
        BindingKind::StorageReadWrite => buffer_layout(Buffer::Storage { read_only: false }),
        BindingKind::Texture | BindingKind::CubeTexture => Kind::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: if entry.kind == BindingKind::CubeTexture {
                wgpu::TextureViewDimension::Cube
            } else {
                wgpu::TextureViewDimension::D2
            },
            multisampled: false,
        },
        BindingKind::DepthTexture => Kind::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        BindingKind::ComparisonSampler => Kind::Sampler(wgpu::SamplerBindingType::Comparison),
        BindingKind::Sampler => Kind::Sampler(wgpu::SamplerBindingType::Filtering),
    };
    wgpu::BindGroupLayoutEntry {
        binding: entry.binding,
        visibility: match entry.visibility {
            Visibility::Graphics => ShaderStages::VERTEX_FRAGMENT,
            Visibility::Compute => ShaderStages::COMPUTE,
        },
        ty,
        count: None,
    }
}

fn buffer_layout(ty: wgpu::BufferBindingType) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}
