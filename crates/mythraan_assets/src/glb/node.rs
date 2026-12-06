use gltf::scene::Transform;
use mythraan_math::glam::{DMat3, DQuat, DVec3, Mat4, Vec3};

use super::GlbError;

pub(super) struct NodeTransform {
    linear: DMat3,
    normal: DMat3,
    translation: DVec3,
    reflected: bool,
}

impl NodeTransform {
    pub(super) fn prepare(transform: Transform) -> Result<Self, GlbError> {
        let (translation, rotation, scale) = match transform {
            Transform::Matrix { matrix } if Mat4::from_cols_array_2d(&matrix) == Mat4::IDENTITY => {
                (Vec3::ZERO, DQuat::IDENTITY, DVec3::ONE)
            }
            Transform::Decomposed {
                translation,
                rotation,
                scale,
            } => (
                Vec3::from_array(translation),
                DQuat::from_array(rotation.map(f64::from)),
                DVec3::from_array(scale.map(f64::from)),
            ),
            _ => {
                return Err(GlbError::Unsupported(
                    "expected a decomposed node transform",
                ));
            }
        };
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
        Ok(Self {
            linear,
            normal: linear.inverse().transpose(),
            translation: translation.as_dvec3(),
            reflected: linear.determinant() < 0.0,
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

    pub(super) fn normal(&self, source: Vec3) -> Vec3 {
        if self.linear == DMat3::IDENTITY {
            return source;
        }
        (self.normal * source.as_dvec3()).normalize().as_vec3()
    }

    pub(super) fn preserve_winding(&self, indices: &mut [u32]) {
        if self.reflected {
            for [_, second, third] in indices.as_chunks_mut::<3>().0 {
                std::mem::swap(second, third);
            }
        }
    }
}
