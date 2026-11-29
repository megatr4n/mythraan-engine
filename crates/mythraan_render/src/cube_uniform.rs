use mythraan_math::glam::Mat4;

pub(crate) const SIZE: usize = 192;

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

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::Vec3;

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
