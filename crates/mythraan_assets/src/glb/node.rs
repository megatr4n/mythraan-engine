use gltf::scene::Transform;
use mythraan_math::glam::{DVec3, Mat4, Vec3};

use super::GlbError;

pub(super) struct NodeTransform {
    translation: DVec3,
}

impl NodeTransform {
    pub(super) fn prepare(transform: Transform) -> Result<Self, GlbError> {
        let translation = match transform {
            Transform::Matrix { matrix } if Mat4::from_cols_array_2d(&matrix) == Mat4::IDENTITY => {
                Vec3::ZERO
            }
            Transform::Decomposed {
                translation,
                rotation: [x, y, z, w],
                scale,
            } if [x, y, z] == [0.0; 3] && w.abs() == 1.0 && scale == [1.0; 3] => {
                Vec3::from_array(translation)
            }
            _ => {
                return Err(GlbError::Unsupported(
                    "expected a translation-only node transform",
                ));
            }
        };
        if !translation.is_finite() {
            return Err(GlbError::Geometry("non-finite node translation"));
        }
        Ok(Self {
            translation: translation.as_dvec3(),
        })
    }

    pub(super) fn position(&self, source: Vec3) -> Result<Vec3, GlbError> {
        if self.translation == DVec3::ZERO {
            return Ok(source);
        }
        let position = (source.as_dvec3() + self.translation).as_vec3();
        position
            .is_finite()
            .then_some(position)
            .ok_or(GlbError::Geometry(
                "transformed position exceeds the finite f32 range",
            ))
    }
}
