use super::{GlbError, StaticVertex};

const MAX_MESH_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct MeshBudget(usize);

impl Default for MeshBudget {
    fn default() -> Self {
        Self(MAX_MESH_BYTES)
    }
}

impl MeshBudget {
    pub(super) fn reserve(
        &mut self,
        vertex_count: usize,
        index_count: usize,
    ) -> Result<(), GlbError> {
        let remaining = vertex_count
            .checked_mul(size_of::<StaticVertex>())
            .zip(index_count.checked_mul(size_of::<u32>()))
            .and_then(|(vertices, indices)| vertices.checked_add(indices))
            .and_then(|bytes| self.0.checked_sub(bytes));
        self.0 = remaining.ok_or(GlbError::TooLarge(MAX_MESH_BYTES, "decoded mesh"))?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) const fn with_remaining(bytes: usize) -> Self {
        Self(bytes)
    }
}
