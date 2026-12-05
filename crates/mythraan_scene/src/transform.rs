use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};
use mythraan_reflect::Reflect;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stored local transform, independent of runtime matrix and inspector layout.
#[derive(Clone, Copy, Debug, PartialEq, Reflect, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LocalTransformRecord {
    /// Position in metres along X, Y, and Z.
    pub position: [f32; 3],
    /// Unit quaternion in XYZW order. Squared length may differ from 1 by at most 0.0002.
    pub rotation: [f32; 4],
    /// Finite, positive scale along the local X, Y, and Z axes.
    pub scale: [f32; 3],
}

impl From<Transform> for LocalTransformRecord {
    fn from(transform: Transform) -> Self {
        Self {
            position: transform.translation.to_array(),
            rotation: transform.rotation.to_array(),
            scale: transform.scale.to_array(),
        }
    }
}

impl TryFrom<LocalTransformRecord> for Transform {
    type Error = TransformRecordError;

    fn try_from(record: LocalTransformRecord) -> Result<Self, Self::Error> {
        let translation = Vec3::from_array(record.position);
        let rotation = Quat::from_array(record.rotation);
        let scale = Vec3::from_array(record.scale);
        if !translation.is_finite() {
            return Err(TransformRecordError::Position);
        }
        if !rotation.is_normalized() {
            return Err(TransformRecordError::Rotation);
        }
        if !scale.is_finite() || scale.min_element() <= 0.0 {
            return Err(TransformRecordError::Scale);
        }
        Ok(Self {
            translation,
            rotation,
            scale,
        })
    }
}

/// Violated invariant of a persisted local transform.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum TransformRecordError {
    /// Every position component must be finite.
    #[error("position must be finite")]
    Position,
    /// Rotation must represent a finite unit quaternion.
    #[error("rotation must be a finite unit quaternion in XYZW order")]
    Rotation,
    /// Every scale component must be finite and positive.
    #[error("scale must be finite and strictly positive")]
    Scale,
}
