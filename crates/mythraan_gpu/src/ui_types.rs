/// An integer rectangle in drawable pixels with a top-left origin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelRect {
    /// Horizontal and vertical origin.
    pub origin: [u32; 2],
    /// Width and height.
    pub size: [u32; 2],
}

impl PixelRect {
    /// Rounds point coordinates to pixel edges and clips them to the drawable.
    pub fn from_points(min: [f32; 2], max: [f32; 2], scale: f32, extent: [u32; 2]) -> Option<Self> {
        if !scale.is_finite() || scale <= 0.0 || min.iter().chain(&max).any(|v| v.is_nan()) {
            return None;
        }
        let pixel = |value: f32, axis: usize| {
            ((value * scale).round() as u32).min(extent.get(axis).copied().unwrap_or_default())
        };
        let [left, top] = [pixel(min[0], 0), pixel(min[1], 1)];
        let [right, bottom] = [pixel(max[0], 0), pixel(max[1], 1)];
        let size = [right.checked_sub(left)?, bottom.checked_sub(top)?];
        (!size.contains(&0)).then_some(Self {
            origin: [left, top],
            size,
        })
    }

    /// Reports whether this rectangle is nonempty and inside the drawable.
    pub fn fits(self, extent: [u32; 2]) -> bool {
        !self.size.contains(&0)
            && (0..2).all(|axis| {
                self.origin[axis]
                    .checked_add(self.size[axis])
                    .is_some_and(|end| end <= extent[axis])
            })
    }
}

/// One UI vertex in physical pixels.
pub struct UiVertex {
    /// Position in drawable pixels.
    pub position: [f32; 2],
    /// Normalized atlas coordinates.
    pub uv: [f32; 2],
    /// Premultiplied sRGBA.
    pub color: [u8; 4],
}

/// One clipped and textured list of UI triangles.
pub struct UiMesh {
    /// Painter-local atlas identifier.
    pub texture: u64,
    /// Physical destination scissor.
    pub clip: PixelRect,
    /// Vertices for the local indices.
    pub vertices: Vec<UiVertex>,
    /// Triangle indices.
    pub indices: Vec<u32>,
}

/// Creates an atlas image or replaces a rectangle within an existing image.
pub struct UiTextureUpdate {
    /// Painter-local atlas identifier.
    pub texture: u64,
    /// Top-left origin for a partial update, or none for a full replacement.
    pub origin: Option<[u32; 2]>,
    /// Width and height of the update.
    pub size: [u32; 2],
    /// Packed premultiplied sRGBA pixels, in row order.
    pub pixels: Vec<[u8; 4]>,
}

/// UI geometry and resource changes for one frame.
#[derive(Default)]
pub struct UiFrame {
    /// Atlas uploads scheduled before drawing.
    pub textures: Vec<UiTextureUpdate>,
    /// Triangle batches in paint order.
    pub meshes: Vec<UiMesh>,
    /// Atlases released after this frame is submitted or skipped.
    pub release: Vec<u64>,
}

#[cfg(test)]
mod tests {
    use super::PixelRect;

    #[test]
    fn retina_clip_rounds_shared_edges_and_clamps_to_drawable() {
        let left = PixelRect::from_points([-4.0, -1.5], [120.25, 350.0], 2.0, [800, 600]).unwrap();
        let right = PixelRect::from_points([120.25, 0.0], [400.0, 300.0], 2.0, [800, 600]).unwrap();
        assert_eq!(left.origin, [0, 0]);
        assert_eq!(left.size, [241, 600]);
        assert_eq!(right.origin, [241, 0]);
        assert!(right.fits([800, 600]));
        assert!(PixelRect::from_points([401.0, 5.0], [405.0, 9.0], 2.0, [800, 600]).is_none());
        assert!(PixelRect::from_points([f32::NAN, 5.0], [405.0, 9.0], 2.0, [800, 600]).is_none());
    }
}
