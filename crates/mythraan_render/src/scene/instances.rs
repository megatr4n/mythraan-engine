use std::ops::Range;

use mythraan_math::{glam::Mat3, transform::GlobalTransform};

/// Byte stride of the storage-buffer instance record.
pub const INSTANCE_BYTES: usize = 112;

/// A mesh and material slot pair resolved from a live resource registry.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct BatchKey {
    /// Mesh arena slot.
    pub mesh: usize,
    /// Material arena slot.
    pub material: usize,
}

/// Visible object's transform, grouping key and stable ordering within its group.
pub struct Instance {
    /// Draw grouping key for this instance.
    pub key: BatchKey,
    /// Entity index and generation.
    pub entity: (u32, u32),
    /// Effective model matrix.
    pub model: GlobalTransform,
    /// Inverse transpose of the model's linear part.
    pub normal: Mat3,
}

impl Instance {
    /// Appends the WGSL model and padded normal columns to reserved storage.
    ///
    /// Callers reserve `INSTANCE_BYTES` additional bytes before packing.
    pub fn append_bytes(&self, output: &mut Vec<u8>) {
        for value in self.model.0.to_cols_array() {
            output.extend_from_slice(&value.to_le_bytes());
        }
        for column in self.normal.to_cols_array_2d() {
            for value in [column[0], column[1], column[2], 0.0] {
                output.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
}

/// One contiguous range of instances sharing a mesh and material.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstanceBatch {
    /// Resources shared by the instances.
    pub key: BatchKey,
    /// Range passed to the indexed GPU draw.
    pub instances: Range<u32>,
}

/// Groups opaque instances in place.
///
/// Stable order sorts equal-key instances by entity for repeatable packed bytes.
pub fn sort_instances(instances: &mut [Instance], stable_order: bool) {
    if stable_order {
        instances.sort_unstable_by_key(|instance| (instance.key, instance.entity));
    } else {
        instances.sort_unstable_by_key(|instance| instance.key);
    }
}

/// Reads an already sorted array and visits its contiguous mesh/material groups.
pub fn visit_batches(instances: &[Instance], mut visit: impl FnMut(BatchKey, Range<usize>)) {
    let mut start = 0;
    for batch in instances.chunk_by(|a, b| a.key == b.key) {
        let end = start + batch.len();
        if let Some(first) = batch.first() {
            visit(first.key, start..end);
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::glam::{Mat4, Vec3};

    fn instance(key: BatchKey, entity: u32) -> Instance {
        let model = GlobalTransform(Mat4::from_scale(Vec3::new(2.0, 4.0, 8.0)));
        Instance {
            key,
            entity: (entity, 1),
            model,
            normal: model.normal_matrix().unwrap(),
        }
    }

    #[test]
    fn sort_and_batch_ranges_include_a_nonzero_first_instance() {
        let a = BatchKey {
            mesh: 1,
            material: 1,
        };
        let b = BatchKey {
            mesh: 1,
            material: 2,
        };
        let c = BatchKey {
            mesh: 2,
            material: 1,
        };
        let mut input = [
            instance(b, 3),
            instance(a, 2),
            instance(c, 4),
            instance(a, 1),
        ];
        sort_instances(&mut input, true);
        let mut batches = Vec::new();
        visit_batches(&input, |key, range| batches.push((key, range)));
        assert_eq!(batches, [(a, 0..2), (b, 2..3), (c, 3..4)]);
        assert_eq!(
            input.each_ref().map(|instance| instance.entity.0),
            [1, 2, 3, 4]
        );
        visit_batches(&[], |_, _| panic!("empty input emitted a draw"));
    }

    #[test]
    fn packed_normals_use_inverse_transpose_and_sixteen_byte_columns() {
        let mut bytes = Vec::with_capacity(INSTANCE_BYTES);
        let input = instance(
            BatchKey {
                mesh: 1,
                material: 1,
            },
            0,
        );
        input.append_bytes(&mut bytes);
        assert_eq!(bytes.len(), INSTANCE_BYTES);
        let at = |offset| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!([at(0), at(20), at(40), at(60)], [2.0, 4.0, 8.0, 1.0]);
        assert_eq!([at(64), at(84), at(104)], [0.5, 0.25, 0.125]);
        assert_eq!([at(76), at(92), at(108)], [0.0; 3]);
    }

    #[test]
    fn packs_rotated_nonuniform_normal_columns() {
        use mythraan_math::glam::Quat;

        let rotation = Quat::from_rotation_y(-1.0);
        let scale = Vec3::new(2.0, 0.5, 1.5);
        let mut input = instance(
            BatchKey {
                mesh: 1,
                material: 1,
            },
            0,
        );
        input.model = GlobalTransform(Mat4::from_scale_rotation_translation(
            scale,
            rotation,
            Vec3::ZERO,
        ));
        input.normal = input.model.normal_matrix().unwrap();
        let mut bytes = Vec::with_capacity(INSTANCE_BYTES);
        input.append_bytes(&mut bytes);
        assert_eq!(bytes.len(), INSTANCE_BYTES);
        let at = |offset| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        for (column, axis) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            let offset = 64 + 16 * column;
            let packed = Vec3::new(at(offset), at(offset + 4), at(offset + 8));
            let expected = rotation * (axis / scale);
            assert!(
                packed.abs_diff_eq(expected, 1.0e-6),
                "{packed:?} != {expected:?}"
            );
            assert_eq!(at(offset + 12), 0.0);
        }
    }
}
