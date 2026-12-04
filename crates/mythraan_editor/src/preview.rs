use mythraan_ecs::World;
use mythraan_runtime::{
    PixelRect, StudioCursor, StudioFrame, StudioInput, StudioOverlay, UiFrame, UiMesh,
    UiTextureUpdate, UiVertex, run_studio_layout_preview,
};

pub(crate) const TOP: u32 = 36;
pub(crate) const BOTTOM: u32 = 24;
const BAR: [u8; 4] = [0x15, 0x15, 0x15, 255];
const PANEL: [u8; 4] = [0x1a, 0x1a, 0x1a, 255];
const LINE: [u8; 4] = [0x10, 0x10, 0x10, 255];

/// Opens the empty panel layout around the live studio viewport.
pub fn run_layout_preview() -> Result<(), Box<dyn std::error::Error>> {
    run_studio_layout_preview(Preview::default())
}

#[derive(Default)]
struct Preview {
    atlas_uploaded: bool,
}

impl StudioOverlay for Preview {
    fn replace_surface(&mut self) {
        self.atlas_uploaded = false;
    }

    fn frame(&mut self, input: StudioInput<'_>, _world: &mut World) -> StudioFrame {
        let mut frame = StudioFrame {
            ui: UiFrame::default(),
            viewport: rect(0, 0, 0, 0),
            toggle_grid: false,
            add_prop: None,
            wants_keyboard: false,
            cursor: StudioCursor::Default,
        };
        if let Some(layout) = Layout::new(input.extent) {
            frame.viewport = layout.viewport;
            let mut mesh = UiMesh {
                texture: 0,
                clip: rect(0, 0, input.extent[0], input.extent[1]),
                vertices: Vec::with_capacity(32),
                indices: Vec::with_capacity(48),
            };
            for (rect, color) in layout.surfaces {
                add_rectangle(&mut mesh, rect, color);
            }
            frame.ui.meshes.push(mesh);
            if !std::mem::replace(&mut self.atlas_uploaded, true) {
                frame.ui.textures.push(UiTextureUpdate {
                    texture: 0,
                    origin: None,
                    size: [1, 1],
                    pixels: vec![[255; 4]],
                });
            }
        }
        frame
    }
}

pub(crate) struct Layout {
    pub(crate) viewport: PixelRect,
    pub(crate) outliner_height: u32,
    surfaces: [(PixelRect, [u8; 4]); 8],
}

impl Layout {
    pub(crate) fn new([width, height]: [u32; 2]) -> Option<Self> {
        let middle = height.checked_sub(TOP + BOTTOM)?;
        let sidebar = width.div_ceil(4).max(228).min(width / 2);
        if middle < 2 || sidebar == 0 {
            return None;
        }
        let right = width - sidebar;
        let outliner_height = middle.div_ceil(3);
        let split = TOP + outliner_height;
        let lower = height - BOTTOM;
        Some(Self {
            viewport: rect(0, TOP, right, middle),
            outliner_height,
            surfaces: [
                (rect(0, 0, width, TOP), BAR),
                (rect(0, lower, width, BOTTOM), BAR),
                (rect(right, TOP, sidebar, outliner_height), PANEL),
                (rect(right, split, sidebar, lower - split), PANEL),
                (rect(0, TOP - 1, width, 1), LINE),
                (rect(0, lower, width, 1), LINE),
                (rect(right, split, sidebar, 1), LINE),
                (rect(right, TOP, 1, middle), LINE),
            ],
        })
    }
}

const fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
    PixelRect {
        origin: [x, y],
        size: [width, height],
    }
}

fn add_rectangle(mesh: &mut UiMesh, rect: PixelRect, color: [u8; 4]) {
    let [left, top] = rect.origin.map(|v| v as f32);
    let [width, height] = rect.size.map(|v| v as f32);
    let [right, bottom] = [left + width, top + height];
    let base = mesh.vertices.len() as u32;
    for position in [[left, top], [right, top], [right, bottom], [left, bottom]] {
        mesh.vertices.push(UiVertex {
            position,
            uv: [0.5; 2],
            color,
        });
    }
    mesh.indices
        .extend([0, 1, 2, 0, 2, 3].map(|index| base + index));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_shell_has_exact_panel_bounds_and_grows_with_the_drawable() {
        let reference = Layout::new([1440, 900]).unwrap();
        assert_eq!(reference.viewport, rect(0, 36, 1080, 840));
        let [top, bottom, outliner, inspector, ..] = reference.surfaces;
        assert_eq!(top.0, rect(0, 0, 1440, 36));
        assert_eq!(bottom.0, rect(0, 876, 1440, 24));
        assert_eq!(outliner.0, rect(1080, 36, 360, 280));
        assert_eq!(inspector.0, rect(1080, 316, 360, 560));
        let smaller = Layout::new([961, 540]).unwrap();
        assert_eq!(smaller.viewport, rect(0, 36, 720, 480));
        assert!(
            smaller
                .surfaces
                .iter()
                .all(|(rect, _)| rect.fits([961, 540]))
        );
        assert!(Layout::new([0, 540]).is_none());
        assert!(Layout::new([1440, 60]).is_none());
    }
}
