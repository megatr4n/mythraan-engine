use mythraan_gpu::{ColorFormat, DepthFormat};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TextureId(usize);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BufferId(usize);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Origin {
    Transient,
    Input,
    Output,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Extent {
    Fixed([u32; 2]),
    Drawable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Format {
    Color(ColorFormat),
    Depth(DepthFormat),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TextureUse(u8);

impl TextureUse {
    pub(crate) const COLOR: Self = Self(1 << 0);
    pub(crate) const DEPTH: Self = Self(1 << 1);
    pub(crate) const SAMPLED: Self = Self(1 << 2);
    pub(crate) const COPY_SRC: Self = Self(1 << 3);
    pub(crate) const COPY_DST: Self = Self(1 << 4);
    pub(crate) const PRESENT: Self = Self(1 << 5);

    pub(crate) const fn also(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn allows(self, usage: Self) -> bool {
        usage.0.is_power_of_two() && self.0 & usage.0 == usage.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BufferUse(u8);

impl BufferUse {
    pub(crate) const VERTEX: Self = Self(1 << 0);
    pub(crate) const INDEX: Self = Self(1 << 1);
    pub(crate) const UNIFORM: Self = Self(1 << 2);
    pub(crate) const COPY_SRC: Self = Self(1 << 3);
    pub(crate) const COPY_DST: Self = Self(1 << 4);

    pub(crate) const fn also(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn allows(self, usage: Self) -> bool {
        usage.0.is_power_of_two() && self.0 & usage.0 == usage.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TextureDesc {
    pub(crate) extent: Extent,
    pub(crate) format: Format,
    pub(crate) samples: u32,
    pub(crate) usage: TextureUse,
}

impl TextureDesc {
    pub(crate) fn dimensions(self, drawable: [u32; 2]) -> [u32; 2] {
        match self.extent {
            Extent::Fixed(size) => size,
            Extent::Drawable => drawable,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BufferDesc {
    pub(crate) bytes: u64,
    pub(crate) usage: BufferUse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Desc {
    Texture(TextureDesc),
    Buffer(BufferDesc),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Resource {
    pub(crate) name: &'static str,
    pub(crate) origin: Origin,
    pub(crate) desc: Desc,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Access {
    Texture(TextureId, TextureUse),
    Buffer(BufferId, BufferUse),
}

impl Access {
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Texture(TextureId(id), _) | Self::Buffer(BufferId(id), _) => id,
        }
    }

    fn valid_for(self, resource: Resource, role: Role) -> bool {
        match (self, resource.desc) {
            (Self::Texture(_, usage), Desc::Texture(desc)) => {
                desc.usage.allows(usage)
                    && match role {
                        Role::Read => matches!(usage, TextureUse::SAMPLED | TextureUse::COPY_SRC),
                        Role::Write => match usage {
                            TextureUse::COLOR => matches!(desc.format, Format::Color(_)),
                            TextureUse::DEPTH => matches!(desc.format, Format::Depth(_)),
                            TextureUse::COPY_DST => true,
                            _ => false,
                        },
                        Role::Export => matches!(usage, TextureUse::PRESENT | TextureUse::COPY_SRC),
                    }
            }
            (Self::Buffer(_, usage), Desc::Buffer(desc)) => {
                desc.usage.allows(usage)
                    && match role {
                        Role::Read => matches!(
                            usage,
                            BufferUse::VERTEX
                                | BufferUse::INDEX
                                | BufferUse::UNIFORM
                                | BufferUse::COPY_SRC
                        ),
                        Role::Write => usage == BufferUse::COPY_DST,
                        Role::Export => usage == BufferUse::COPY_SRC,
                    }
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
enum Role {
    Read,
    Write,
    Export,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Store {
    Keep,
    Discard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Write {
    pub(crate) access: Access,
    pub(crate) load: bool,
    pub(crate) store: Store,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Pass {
    pub(crate) name: &'static str,
    pub(crate) reads: Vec<Access>,
    pub(crate) writes: Vec<Write>,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct Graph {
    resources: Vec<Resource>,
    passes: Vec<Pass>,
    exports: Vec<Access>,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum GraphError {
    InvalidResource(usize),
    InvalidDescriptor(&'static str),
    InvalidAccess(&'static str),
    InvalidAttachments(&'static str),
    InvalidOperation(&'static str),
    WritesInput(&'static str),
    MultipleWriters(&'static str),
    Uninitialized(&'static str),
    Discarded(&'static str),
    InPlace(&'static str),
    InvalidExport(&'static str),
    Cycle(Vec<&'static str>),
}

impl Graph {
    pub(crate) fn texture(
        &mut self,
        name: &'static str,
        origin: Origin,
        desc: TextureDesc,
    ) -> TextureId {
        let id = TextureId(self.resources.len());
        self.resources.push(Resource {
            name,
            origin,
            desc: Desc::Texture(desc),
        });
        id
    }

    pub(crate) fn buffer(
        &mut self,
        name: &'static str,
        origin: Origin,
        desc: BufferDesc,
    ) -> BufferId {
        let id = BufferId(self.resources.len());
        self.resources.push(Resource {
            name,
            origin,
            desc: Desc::Buffer(desc),
        });
        id
    }

    pub(crate) fn add_pass(&mut self, pass: Pass) {
        self.passes.push(pass);
    }

    pub(crate) fn export(&mut self, output: Access) {
        self.exports.push(output);
    }

    fn resource(&self, access: Access, role: Role) -> Result<Resource, GraphError> {
        let resource = self
            .resources
            .get(access.index())
            .copied()
            .ok_or(GraphError::InvalidResource(access.index()))?;
        if !access.valid_for(resource, role) {
            return Err(GraphError::InvalidAccess(resource.name));
        }
        Ok(resource)
    }
}

mod compile;

mod plan;
pub(crate) use plan::Plan;
pub(crate) mod frame;
