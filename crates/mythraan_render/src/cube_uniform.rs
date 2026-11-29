use mythraan_math::glam::Mat4;

pub(crate) const SIZE: usize = 192;
pub(crate) const LIT_SIZE: usize = SIZE + 32;
pub(crate) const MATERIAL_SIZE: usize = 16;

pub(crate) fn encode(matrices: [Mat4; 3]) -> [u8; SIZE] {
    let mut bytes = [0; SIZE];
    let values = matrices
        .into_iter()
        .flat_map(|matrix| matrix.to_cols_array());
    for (slot, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *slot = value.to_le_bytes();
    }
    bytes
}

pub(crate) fn encode_lit(matrices: [Mat4; 3], light: [[f32; 4]; 2]) -> [u8; LIT_SIZE] {
    let mut bytes = [0; LIT_SIZE];
    bytes[..SIZE].copy_from_slice(&encode(matrices));
    bytes[SIZE..SIZE + 16].copy_from_slice(&encode_vec4(light[0]));
    bytes[SIZE + 16..].copy_from_slice(&encode_vec4(light[1]));
    bytes
}

pub(crate) fn encode_vec4(values: [f32; 4]) -> [u8; MATERIAL_SIZE] {
    let mut bytes = [0; MATERIAL_SIZE];
    for (slot, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *slot = value.to_le_bytes();
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

    #[test]
    fn packs_lit_records_after_the_debug_prefix() {
        let matrices = [Mat4::IDENTITY; 3];
        let values = [[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]];
        let bytes = encode_lit(matrices, values);
        assert_eq!(bytes.len(), 224);
        assert_eq!(&bytes[..192], &encode(matrices));
        for (slot, value) in bytes[192..].as_chunks::<4>().0.iter().zip(values.concat()) {
            assert_eq!(*slot, value.to_le_bytes());
        }
        let material = encode_vec4([0.25, 0.5, 0.75, 1.0]);
        assert_eq!(material.len(), 16);
        assert_eq!(&material[12..], &1.0_f32.to_le_bytes());
    }

    #[test]
    fn packs_columns_at_wgsl_matrix_offsets() {
        let model = Mat4::from_translation(Vec3::new(2.0, 3.0, 4.0));
        let view = Mat4::from_scale(Vec3::new(5.0, 6.0, 7.0));
        let projection = Mat4::from_cols_array(&std::array::from_fn(|i| (100 + i) as f32));
        let bytes = encode([model, view, projection]);
        let read = |offset| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(read(48), 2.0);
        assert_eq!(read(64 + 20), 6.0);
        assert_eq!(read(128 + 12), 103.0);
        assert_eq!(read(188), 115.0);
        assert_eq!(&bytes[48..52], &[0, 0, 0, 64]);
    }
}
