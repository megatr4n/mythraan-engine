use crate::slots::Key;

/// Identifies a validated WGSL module on a GPU device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ShaderHandle(pub(crate) Key);

/// Identifies a cached bind-group layout.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BindGroupLayoutHandle(pub(crate) Key);

/// Color formats supported by the renderer API.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ColorFormat {
    /// Linear RGBA with eight bits per channel.
    Rgba8,
    /// sRGB RGBA with eight bits per channel.
    Rgba8Srgb,
    /// Linear BGRA with eight bits per channel.
    Bgra8,
    /// sRGB BGRA with eight bits per channel.
    Bgra8Srgb,
    /// Linear RGBA with 16-bit floating-point channels.
    Rgba16Float,
}

/// Format of a floating-point vertex attribute.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum VertexFormat {
    /// Two 32-bit components.
    Float32x2,
    /// Three 32-bit components.
    Float32x3,
    /// Four 32-bit components.
    Float32x4,
}

/// Supported depth-only render attachment formats.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DepthFormat {
    /// Single-component, 32-bit floating-point depth.
    Depth32Float,
}

/// Vertex attribute within one vertex buffer.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct VertexAttribute {
    /// Byte offset within a vertex.
    pub offset: u64,
    /// Shader location of the attribute.
    pub location: u32,
    /// Format of the attribute.
    pub format: VertexFormat,
}

/// Layout of one vertex-rate buffer.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct VertexLayout {
    /// Byte stride between vertices.
    pub stride: u64,
    /// Attributes present in this buffer.
    pub attributes: Vec<VertexAttribute>,
}

/// Descriptor for a single-color, triangle-list render pipeline.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RenderPipelineDesc {
    /// Module providing both render stages.
    pub shader: ShaderHandle,
    /// Explicit WGSL group layouts in group order.
    pub groups: Vec<BindGroupLayoutHandle>,
    /// Vertex entry point.
    pub vertex_entry: String,
    /// Fragment entry point.
    pub fragment_entry: String,
    /// Buffer layouts in vertex-slot order.
    pub vertex_buffers: Vec<VertexLayout>,
    /// Format of the color attachment.
    pub target: ColorFormat,
}

impl RenderPipelineDesc {
    pub(crate) fn canonicalize(&mut self) {
        for buffer in &mut self.vertex_buffers {
            buffer
                .attributes
                .sort_unstable_by_key(|attribute| attribute.location);
        }
    }
}

/// Vertex-only, forward-Z depth pipeline for opaque instanced casters.
#[derive(Clone, Debug)]
pub struct ShadowPipelineDesc {
    /// WGSL vertex shader.
    pub shader: ShaderHandle,
    /// Bind group layouts in group order.
    pub groups: Vec<BindGroupLayoutHandle>,
    /// Name of the vertex entry point.
    pub vertex_entry: String,
    /// Vertex-rate mesh layouts.
    pub vertex_buffers: Vec<VertexLayout>,
    /// Positive constant offset pushes caster depth away from the light.
    pub constant_bias: i32,
    /// Finite raster bias proportional to the depth slope.
    pub slope_bias: f32,
}

/// Descriptor for one compute entry point with explicit group layouts.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ComputePipelineDesc {
    /// Validated shader module.
    pub shader: ShaderHandle,
    /// Layouts in WGSL group order.
    pub groups: Vec<BindGroupLayoutHandle>,
    /// Compute entry point.
    pub entry: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::Slots;

    #[test]
    fn render_key_normalizes_attributes_and_preserves_semantic_differences() {
        let mut shaders = Slots::default();
        let shader = ShaderHandle(shaders.insert(()));
        let a = VertexAttribute {
            offset: 0,
            location: 0,
            format: VertexFormat::Float32x2,
        };
        let b = VertexAttribute {
            offset: 8,
            location: 1,
            format: VertexFormat::Float32x2,
        };
        let mut first = RenderPipelineDesc {
            shader,
            groups: Vec::new(),
            vertex_entry: "vs".into(),
            fragment_entry: "fs".into(),
            vertex_buffers: vec![VertexLayout {
                stride: 16,
                attributes: vec![b, a],
            }],
            target: ColorFormat::Bgra8Srgb,
        };
        let mut same = first.clone();
        same.vertex_buffers[0].attributes.reverse();
        first.canonicalize();
        same.canonicalize();
        assert_eq!(first, same);
        same.target = ColorFormat::Bgra8;
        assert_ne!(first, same);
        same.target = first.target;
        same.shader = ShaderHandle(shaders.insert(()));
        assert_ne!(first, same);
    }
}
