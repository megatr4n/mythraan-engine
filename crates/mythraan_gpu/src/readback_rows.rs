/// Tightly packed RGBA8 rows laid out in a GPU transfer buffer.
pub(crate) struct RgbaRows {
    pub(crate) pitch: u32,
    width_bytes: u32,
    height: u32,
}

impl RgbaRows {
    pub(crate) fn new([width, height]: [u32; 2], alignment: u32) -> Option<Self> {
        let width_bytes = width.checked_mul(4)?;
        if width_bytes == 0 || height == 0 || alignment == 0 {
            return None;
        }
        let pitch = width_bytes.checked_next_multiple_of(alignment)?;
        Some(Self {
            pitch,
            width_bytes,
            height,
        })
    }

    pub(crate) fn size(&self) -> u64 {
        u64::from(self.pitch) * u64::from(self.height)
    }

    pub(crate) fn packed(&self, padded: &[u8]) -> Option<Vec<u8>> {
        let size = usize::try_from(self.size()).ok()?;
        if padded.len() != size {
            return None;
        }
        let packed_size =
            usize::try_from(u64::from(self.width_bytes) * u64::from(self.height)).ok()?;
        let mut data = Vec::new();
        data.try_reserve_exact(packed_size).ok()?;
        for row in padded.chunks_exact(self.pitch as usize) {
            data.extend_from_slice(&row[..self.width_bytes as usize]);
        }
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_row_padding_in_top_to_bottom_order() {
        let layout = RgbaRows::new([1, 2], 8).unwrap();
        let bytes = [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 0, 0, 0, 0];
        assert_eq!(layout.pitch, 8);
        assert_eq!(layout.packed(&bytes).unwrap(), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(layout.packed(&bytes[..15]).is_none());
        let golden = RgbaRows::new([96, 96], 256).unwrap();
        assert_eq!(golden.pitch, 512);
        assert_eq!(golden.size(), 512 * 96);
        assert!(RgbaRows::new([0, 1], 256).is_none());
        assert!(RgbaRows::new([u32::MAX, 1], 256).is_none());
    }
}
