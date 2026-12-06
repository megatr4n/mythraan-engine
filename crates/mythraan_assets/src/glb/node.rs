use gltf::scene::Transform;
use mythraan_math::{
    glam::{DMat3, DQuat, DVec3, Mat4, Vec3},
    transform::GlobalTransform,
};

use super::GlbError;

pub(super) struct NodeTransform {
    linear: DMat3,
    normal: DMat3,
    translation: DVec3,
    reflected: bool,
}

impl NodeTransform {
    pub(super) fn prepare(transform: Transform) -> Result<Self, GlbError> {
        let (linear, translation) = match transform {
            Transform::Matrix { matrix } => {
                let matrix = Mat4::from_cols_array_2d(&matrix);
                if GlobalTransform(matrix).try_to_transform().is_none() {
                    return Err(GlbError::Geometry(
                        "node matrix must be a finite, nonsingular TRS",
                    ));
                }
                let matrix = matrix.as_dmat4();
                (DMat3::from_mat4(matrix), matrix.w_axis.truncate())
            }
            Transform::Decomposed {
                translation,
                rotation,
                scale,
            } => Self::from_trs(translation, rotation, scale)?,
        };
        Ok(Self {
            linear,
            normal: linear.inverse().transpose(),
            translation,
            reflected: linear.determinant() < 0.0,
        })
    }

    fn from_trs(
        translation: [f32; 3],
        rotation: [f32; 4],
        scale: [f32; 3],
    ) -> Result<(DMat3, DVec3), GlbError> {
        let translation = DVec3::from_array(translation.map(f64::from));
        let rotation = DQuat::from_array(rotation.map(f64::from));
        let scale = DVec3::from_array(scale.map(f64::from));
        if !translation.is_finite() {
            return Err(GlbError::Geometry("non-finite node translation"));
        }
        let rotation_length = rotation.length_squared();
        if !rotation_length.is_finite() || (rotation_length - 1.0).abs() > 2.0e-4 {
            return Err(GlbError::Geometry(
                "node rotation must be a finite unit quaternion",
            ));
        }
        if !scale.is_finite() || scale.cmpeq(DVec3::ZERO).any() {
            return Err(GlbError::Geometry("node scale must be finite and nonzero"));
        }
        let linear = DMat3::from_quat(rotation.normalize()) * DMat3::from_diagonal(scale);
        Ok((linear, translation))
    }

    pub(super) fn compose(&self, child: Self) -> Result<Self, GlbError> {
        let linear = self.linear * child.linear;
        // The inverse transpose of parent * child is parent^-T * child^-T.
        let normal = self.normal * child.normal;
        let translation = self.linear * child.translation + self.translation;
        if !linear.is_finite() || !normal.is_finite() || !translation.is_finite() {
            return Err(GlbError::Geometry("non-finite composed node transform"));
        }
        Ok(Self {
            linear,
            normal,
            translation,
            reflected: self.reflected ^ child.reflected,
        })
    }

    pub(super) fn position(&self, source: Vec3) -> Result<Vec3, GlbError> {
        if self.linear == DMat3::IDENTITY && self.translation == DVec3::ZERO {
            return Ok(source);
        }
        let position = (self.linear * source.as_dvec3() + self.translation).as_vec3();
        position
            .is_finite()
            .then_some(position)
            .ok_or(GlbError::Geometry(
                "transformed position exceeds the finite f32 range",
            ))
    }

    pub(super) fn normal(&self, source: Vec3) -> Result<Vec3, GlbError> {
        if self.linear == DMat3::IDENTITY {
            return Ok(source);
        }
        let normal = self.normal * source.as_dvec3();
        if let Some(unit) = normal.try_normalize() {
            return Ok(unit.as_vec3());
        }
        let magnitude = normal.abs().max_element();
        if !normal.is_finite() || magnitude == 0.0 {
            return Err(GlbError::Geometry("transformed normal is invalid"));
        }
        // Scaling before normalization keeps length calculations finite at deep scales.
        Ok((normal / magnitude).normalize().as_vec3())
    }

    pub(super) fn preserve_winding(&self, indices: &mut [u32]) {
        if self.reflected {
            for [_, second, third] in indices.as_chunks_mut::<3>().0 {
                std::mem::swap(second, third);
            }
        }
    }
}
