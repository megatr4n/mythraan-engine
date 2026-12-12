use mythraan_assets::{BaseColorTexture, MetallicRoughness};
use mythraan_gpu::{Gpu, GpuError};

use super::SceneRenderer;
use crate::scene::{
    Material, MaterialRef, Mesh, MeshRef,
    components::SceneMaterial,
    gpu_data::{GpuMesh, MaterialUploads},
    graph::{GraphCatalog, SceneGraph},
};

mod limits;
#[cfg(test)]
mod tests;

/// An already-decoded mesh and its opaque base color material.
pub struct ModelPart {
    /// Packed geometry for this part.
    pub mesh: Mesh,
    /// Linear base color factor.
    pub material: Material,
    /// Optional decoded sRGB base color image and sampler settings.
    pub base_color_texture: Option<BaseColorTexture>,
}

/// One decoded opaque model part using glTF metallic-roughness lighting.
pub struct PbrModelPart {
    /// Mesh and base color, with the same layout as legacy opaque parts.
    pub base: ModelPart,
    /// Surface factors and optional linear G/B map.
    pub surface: MetallicRoughness,
}

struct UploadPart {
    mesh: Mesh,
    material: SceneMaterial,
}

impl UploadPart {
    fn new(base: ModelPart, surface: Option<MetallicRoughness>) -> Self {
        Self {
            mesh: base.mesh,
            material: SceneMaterial {
                color: base.material,
                texture: base.base_color_texture,
                surface,
            },
        }
    }
}

/// Where registration failed. Part numbers start at one in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelUploadStage {
    /// Checking the scene device or the part count.
    Model,
    /// Checking or creating the numbered part's geometry.
    Mesh(usize),
    /// Checking or creating the numbered part's material.
    Material(usize),
    /// Preparing an updated render graph.
    Graph,
}

/// Registration stage and original GPU or descriptor error.
pub type ModelUploadError = (ModelUploadStage, GpuError);

impl SceneRenderer {
    pub(crate) async fn edit_mesh(
        &mut self,
        gpu: &mut Gpu,
        reference: &MeshRef,
        mesh: Option<Mesh>,
    ) -> Result<(), GpuError> {
        self.edit_mesh_checked(gpu, reference, mesh, || Ok(()))
            .await
    }

    async fn edit_mesh_checked(
        &mut self,
        gpu: &mut Gpu,
        reference: &MeshRef,
        mesh: Option<Mesh>,
        check: impl FnOnce() -> Result<(), GpuError>,
    ) -> Result<(), GpuError> {
        gpu.check_resource_scope(&self.gpu_data.ownership)?;
        let slot = reference.slot();
        if self.resources.mesh(reference).is_none() {
            return Err(GpuError::InvalidHandle("scene mesh"));
        }
        let upload = match &mesh {
            Some(mesh) => Some(GpuMesh::upload(gpu, mesh).await?),
            None => None,
        };
        let replacement =
            if let Some((current, table)) = self.graph.as_ref().zip(self.table.as_ref()) {
                Some(
                    SceneGraph::from_catalog(
                        gpu,
                        GraphCatalog {
                            active: &self.gpu_data,
                            mesh_edit: Some((slot, upload.as_ref())),
                            meshes: &[],
                            images: &[],
                        },
                        table.bytes as u64,
                        current.size,
                        self.color,
                        current.output,
                        self.gpu_data.shadow.as_ref(),
                    )
                    .await?,
                )
            } else {
                None
            };
        check()?;
        if let Some(mesh) = mesh {
            let current = self
                .resources
                .mesh_mut(reference)
                .ok_or(GpuError::InvalidHandle("scene mesh"))?;
            *current = mesh;
        } else {
            self.resources.remove_mesh(reference);
        }
        self.gpu_data.meshes[slot] = upload;
        if let Some(graph) = replacement {
            self.graph = Some(graph);
            self.rebuilt = true;
        }
        self.created = true;
        Ok(())
    }

    /// Registers all mesh and material pairs of one decoded model.
    ///
    /// Pairs are returned in the input order and remain usable for the lifetime
    /// of this scene. Each successful registration owns independent resources.
    /// Shared images and equivalent samplers are uploaded once per batch.
    ///
    /// Accepts 1–128 parts, at most 64 MiB of packed geometry including index
    /// padding, and at most 64 MiB of distinct RGBA8 images. Each image axis
    /// must be between 1 and 4096 pixels and within the device limit.
    ///
    /// # Errors
    /// Returns the failed stage and underlying error. The active catalog and
    /// graph are preserved. Staged resources retire after submitted work.
    pub async fn register_model(
        &mut self,
        gpu: &mut Gpu,
        parts: Vec<ModelPart>,
    ) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError> {
        self.register_model_checked(gpu, parts, |_| Ok(())).await
    }

    async fn register_model_checked(
        &mut self,
        gpu: &mut Gpu,
        parts: Vec<ModelPart>,
        check: impl FnMut(ModelUploadStage) -> Result<(), GpuError>,
    ) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError> {
        let parts = parts
            .into_iter()
            .map(|part| UploadPart::new(part, None))
            .collect();
        self.register_batch(gpu, parts, check).await
    }

    /// Registers opaque metallic-roughness parts in one atomic batch.
    ///
    /// Returns references in source order under the same limits as
    /// `register_model`. Both texture roles share the image byte budget.
    ///
    /// # Errors
    /// Returns the failed stage and its cause while preserving the active scene.
    pub async fn register_pbr_model(
        &mut self,
        gpu: &mut Gpu,
        parts: Vec<PbrModelPart>,
    ) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError> {
        let parts = parts
            .into_iter()
            .map(|part| UploadPart::new(part.base, Some(part.surface)))
            .collect();
        self.register_batch(gpu, parts, |_| Ok(())).await
    }

    async fn register_batch(
        &mut self,
        gpu: &mut Gpu,
        parts: Vec<UploadPart>,
        mut check: impl FnMut(ModelUploadStage) -> Result<(), GpuError>,
    ) -> Result<Vec<(MeshRef, MaterialRef)>, ModelUploadError> {
        let device_error = |error| (ModelUploadStage::Model, error);
        gpu.check_resource_scope(&self.gpu_data.ownership)
            .map_err(device_error)?;
        limits::validate(&parts)?;
        let mut ownership = gpu.resource_scope().map_err(device_error)?;
        let mut uploads = MaterialUploads::new(self.gpu_data.surface_fallback.clone());
        let mut meshes = Vec::with_capacity(parts.len());
        let mut groups = Vec::with_capacity(parts.len());
        for (index, part) in parts.iter().enumerate() {
            let mesh_error = |error| (ModelUploadStage::Mesh(index + 1), error);
            meshes.push(GpuMesh::upload(gpu, &part.mesh).await.map_err(mesh_error)?);
            check(ModelUploadStage::Mesh(index + 1)).map_err(mesh_error)?;

            let material_error = |error| (ModelUploadStage::Material(index + 1), error);
            let group = uploads
                .upload(
                    gpu,
                    &mut ownership,
                    &self.gpu_data.material_layout,
                    &part.material,
                )
                .await
                .map_err(material_error)?;
            groups.push(group);
            check(ModelUploadStage::Material(index + 1)).map_err(material_error)?;
        }

        let graph_error = |error| (ModelUploadStage::Graph, error);
        let replacement = if let Some(current) = &self.graph {
            let table = self
                .table
                .as_ref()
                .ok_or_else(|| graph_error(GpuError::InvalidDescriptor("missing scene table")))?;
            let replacement = SceneGraph::from_catalog(
                gpu,
                GraphCatalog {
                    active: &self.gpu_data,
                    mesh_edit: None,
                    meshes: &meshes,
                    images: &uploads.extents,
                },
                table.bytes as u64,
                current.size,
                self.color,
                current.output,
                self.gpu_data.shadow.as_ref(),
            )
            .await
            .map_err(graph_error)?;
            check(ModelUploadStage::Graph).map_err(graph_error)?;
            Some(replacement)
        } else {
            None
        };
        gpu.check_resource_scope(&ownership).map_err(device_error)?;

        // Both upload vectors are complete. Publishing touches only CPU state.
        let mut references = Vec::with_capacity(parts.len());
        for ((part, mesh), group) in parts.into_iter().zip(meshes).zip(groups) {
            let mesh_ref = self.resources.insert_mesh(part.mesh);
            let material_ref = self.resources.insert_model_material(part.material);
            set_slot(&mut self.gpu_data.meshes, mesh_ref.slot(), mesh);
            set_slot(&mut self.gpu_data.materials, material_ref.slot(), group);
            references.push((mesh_ref, material_ref));
        }
        self.gpu_data.material_images.extend(uploads.extents);
        self.gpu_data.model_ownership.push(ownership);
        if let Some(replacement) = replacement {
            self.graph = Some(replacement);
            self.rebuilt = true;
        }
        self.created = true;
        Ok(references)
    }
}

fn set_slot<T>(slots: &mut Vec<Option<T>>, slot: usize, value: T) {
    if slot >= slots.len() {
        slots.resize_with(slot + 1, || None);
    }
    if let Some(entry) = slots.get_mut(slot) {
        *entry = Some(value);
    }
}
