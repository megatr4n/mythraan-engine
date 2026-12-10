use std::{collections::HashSet, sync::Arc};

use mythraan_assets::{DecodedTexture, TextureRole};
use mythraan_gpu::GpuError;

use super::{ModelUploadError, ModelUploadStage, UploadPart};
use crate::scene::gpu_data::GpuMesh;

const MAX_PARTS: usize = 128;
const MAX_AXIS: u32 = 4096;
const MAX_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn validate(parts: &[UploadPart]) -> Result<(), ModelUploadError> {
    check_part_count(parts.len()).map_err(|error| (ModelUploadStage::Model, error))?;
    let mut budget = Budget::default();
    for (index, part) in parts.iter().enumerate() {
        let mesh_error = |error| (ModelUploadStage::Mesh(index + 1), error);
        GpuMesh::validate(&part.mesh).map_err(mesh_error)?;
        budget
            .mesh(part.mesh.vertices.len(), part.mesh.indices.len())
            .map_err(mesh_error)?;
        let material_error = |error| (ModelUploadStage::Material(index + 1), error);
        if let Some(image) = &part.material.texture {
            budget
                .check_image(
                    &image.pixels,
                    TextureRole::Srgb,
                    "base color image must be sRGB",
                )
                .map_err(material_error)?;
        }
        if let Some(surface) = &part.material.surface {
            if ![surface.metallic, surface.roughness]
                .into_iter()
                .all(|value| (0.0..=1.0).contains(&value))
            {
                return Err(material_error(GpuError::InvalidDescriptor(
                    "surface factors must be in [0, 1]",
                )));
            }
            if let Some(image) = &surface.texture {
                budget
                    .check_image(
                        &image.pixels,
                        TextureRole::Linear,
                        "metallic-roughness image must be linear",
                    )
                    .map_err(material_error)?;
            }
        }
    }
    Ok(())
}

fn check_part_count(count: usize) -> Result<(), GpuError> {
    if !(1..=MAX_PARTS).contains(&count) {
        return Err(GpuError::InvalidDescriptor(
            "model must have 1 to 128 parts",
        ));
    }
    Ok(())
}

fn check_image_size([width, height]: [u32; 2], bytes: usize) -> Result<(), GpuError> {
    if !(1..=MAX_AXIS).contains(&width) || !(1..=MAX_AXIS).contains(&height) {
        return Err(GpuError::InvalidDescriptor(
            "model texture axes must be 1 to 4096 pixels",
        ));
    }
    if bytes != width as usize * height as usize * 4 {
        return Err(GpuError::InvalidDescriptor(
            "model texture bytes do not match its extent",
        ));
    }
    Ok(())
}

#[derive(Default)]
struct Budget {
    geometry: usize,
    pixels: usize,
    images: HashSet<usize>,
}

impl Budget {
    fn check_image(
        &mut self,
        image: &Arc<DecodedTexture>,
        role: TextureRole,
        reason: &'static str,
    ) -> Result<(), GpuError> {
        if image.role() != role {
            return Err(GpuError::InvalidDescriptor(reason));
        }
        let bytes = image.rgba8().len();
        check_image_size(image.extent(), bytes)?;
        self.image(Arc::as_ptr(image).addr(), bytes)
    }

    fn mesh(&mut self, vertices: usize, indices: usize) -> Result<(), GpuError> {
        let bytes = indices
            .checked_next_multiple_of(4)
            .and_then(|padded| vertices.checked_add(padded));
        add_bytes(&mut self.geometry, bytes, "model geometry exceeds 64 MiB")
    }

    fn image(&mut self, image: usize, bytes: usize) -> Result<(), GpuError> {
        if !self.images.contains(&image) {
            add_bytes(
                &mut self.pixels,
                Some(bytes),
                "model texture data exceeds 64 MiB",
            )?;
            self.images.insert(image);
        }
        Ok(())
    }
}

fn add_bytes(
    total: &mut usize,
    bytes: Option<usize>,
    message: &'static str,
) -> Result<(), GpuError> {
    *total = bytes
        .and_then(|bytes| total.checked_add(bytes))
        .filter(|&sum| sum <= MAX_BYTES)
        .ok_or(GpuError::InvalidDescriptor(message))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ModelPart;
    use crate::scene::{Material, Mesh, material_tests::base_color_texture};

    #[test]
    fn model_upload_limits_reject_empty_and_excess_parts() {
        assert!(check_part_count(1).is_ok());
        assert!(check_part_count(128).is_ok());
        assert!(check_part_count(0).is_err());
        assert!(check_part_count(129).is_err());
    }

    #[test]
    fn model_upload_limits_check_extent_and_rgba_byte_count() {
        assert!(check_image_size([4096; 2], MAX_BYTES).is_ok());
        assert!(check_image_size([4097, 1], 4097 * 4).is_err());
        assert!(check_image_size([0, 1], 0).is_err());
        assert!(check_image_size([2; 2], 15).is_err());
    }

    #[test]
    fn model_upload_limits_count_padded_indices_and_overflow() {
        let mut budget = Budget::default();
        assert!(budget.mesh(MAX_BYTES - 8, 6).is_ok());
        assert!(budget.mesh(1, 0).is_err());
        assert!(Budget::default().mesh(MAX_BYTES - 7, 6).is_err());
        assert!(Budget::default().mesh(usize::MAX, 1).is_err());
        assert!(Budget::default().mesh(0, usize::MAX).is_err());
    }

    #[test]
    fn model_upload_limits_charge_shared_images_once() {
        let mut budget = Budget::default();
        assert!(budget.image(1, MAX_BYTES - 4).is_ok());
        assert!(budget.image(1, MAX_BYTES - 4).is_ok());
        assert!(budget.image(2, 4).is_ok());
        assert!(budget.image(3, 1).is_err());
        assert!(Budget::default().image(1, MAX_BYTES + 1).is_err());
    }

    #[test]
    fn model_upload_limits_report_the_part_and_kind_of_descriptor_error() {
        let make_part = || {
            UploadPart::new(
                ModelPart {
                    mesh: Mesh::unit_cube(),
                    material: Material { base: [1.0; 4] },
                    base_color_texture: Some(base_color_texture(TextureRole::Srgb)),
                },
                None,
            )
        };
        let mut parts = [make_part(), make_part()];
        assert!(validate(&parts).is_ok());
        parts[1].material.texture = Some(base_color_texture(TextureRole::Linear));
        assert!(matches!(
            validate(&parts),
            Err((
                ModelUploadStage::Material(2),
                GpuError::InvalidDescriptor("base color image must be sRGB")
            ))
        ));
        parts[0].mesh.indices = Box::new([]);
        assert!(matches!(
            validate(&parts),
            Err((ModelUploadStage::Mesh(1), GpuError::InvalidDescriptor(_)))
        ));
    }
}
