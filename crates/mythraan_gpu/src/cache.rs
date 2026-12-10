use std::{collections::HashMap, hash::Hash};

/// Shader stages that can access a binding.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Visibility {
    /// Vertex and fragment stages.
    Graphics,
    /// The compute stage.
    Compute,
}

/// Expected kind of GPU resource for a shader binding.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BindingKind {
    /// Uniform buffer.
    Uniform,
    /// Read-only storage buffer.
    StorageReadOnly,
    /// Read/write storage buffer.
    StorageReadWrite,
    /// Filterable two-dimensional color texture.
    Texture,
    /// Filterable, mipmapped color cubemap.
    CubeTexture,
    /// Single-sampled depth texture.
    DepthTexture,
    /// Depth comparison sampler.
    ComparisonSampler,
    /// Filtering sampler.
    Sampler,
}

/// Layout entry for one shader binding.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct BindingLayout {
    /// The WGSL binding number.
    pub binding: u32,
    /// Resource expected at this binding.
    pub kind: BindingKind,
    /// Stages that can access the resource.
    pub visibility: Visibility,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct LayoutKey(Box<[BindingLayout]>);

impl LayoutKey {
    pub(crate) fn new(input: &[BindingLayout]) -> Option<Self> {
        let mut entries = input.to_vec();
        entries.sort_unstable_by_key(|entry| entry.binding);
        entries.dedup_by_key(|entry| entry.binding);
        (entries.len() == input.len()).then(|| Self(entries.into_boxed_slice()))
    }

    pub(crate) fn entries(&self) -> &[BindingLayout] {
        &self.0
    }
}

pub(crate) struct Cache<K, V>(HashMap<K, V>);

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash, V: Eq> Cache<K, V> {
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        self.0.get(key)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) {
        self.0.insert(key, value);
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&K, &V)> {
        self.0.iter()
    }

    pub(crate) fn remove_value(&mut self, value: &V) {
        self.0.retain(|_, cached| cached != value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIFORM: BindingLayout = BindingLayout {
        binding: 4,
        kind: BindingKind::Uniform,
        visibility: Visibility::Graphics,
    };

    const TEXTURE: BindingLayout = BindingLayout {
        binding: 0,
        kind: BindingKind::Texture,
        visibility: Visibility::Compute,
    };

    #[test]
    fn keys_canonicalize_binding_order_and_reject_duplicates() {
        let first = LayoutKey::new(&[UNIFORM, TEXTURE]).unwrap();
        let same = LayoutKey::new(&[TEXTURE, UNIFORM]).unwrap();
        assert_eq!(first, same);
        assert_eq!(first.entries(), &[TEXTURE, UNIFORM]);
        assert!(LayoutKey::new(&[UNIFORM, UNIFORM]).is_none());
        let changed = LayoutKey::new(&[
            TEXTURE,
            BindingLayout {
                kind: BindingKind::StorageReadOnly,
                ..UNIFORM
            },
        ])
        .unwrap();
        assert_ne!(first, changed);
        let changes_stage = LayoutKey::new(&[
            TEXTURE,
            BindingLayout {
                visibility: Visibility::Compute,
                ..UNIFORM
            },
        ])
        .unwrap();
        assert_ne!(first, changes_stage);
    }

    #[test]
    fn equivalent_keys_hit_and_retired_handles_are_evicted() {
        let mut cache = Cache::default();
        cache.insert(LayoutKey::new(&[UNIFORM, TEXTURE]).unwrap(), 7);
        let reordered = LayoutKey::new(&[TEXTURE, UNIFORM]).unwrap();
        let distinct = LayoutKey::new(&[UNIFORM]).unwrap();
        assert_eq!(cache.get(&reordered), Some(&7));
        assert_eq!(cache.get(&distinct), None);
        cache.insert(distinct.clone(), 8);
        cache.remove_value(&7);
        assert_eq!(cache.get(&reordered), None);
        assert_eq!(cache.get(&distinct), Some(&8));
        assert_eq!(cache.entries().count(), 1);
    }
}
