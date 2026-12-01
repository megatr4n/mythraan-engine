use std::{
    collections::VecDeque,
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub(crate) struct Key {
    owner: Arc<()>,
    slot: usize,
    generation: u64,
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.slot == other.slot
            && self.generation == other.generation
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.owner).hash(state);
        self.slot.hash(state);
        self.generation.hash(state);
    }
}

pub(crate) struct Slots<T> {
    owner: Arc<()>,
    entries: Vec<Entry<T>>,
    free: Vec<usize>,
    retired: VecDeque<(u64, T)>,
}

struct Entry<T> {
    generation: u64,
    value: Option<T>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            owner: Arc::new(()),
            entries: Vec::new(),
            free: Vec::new(),
            retired: VecDeque::new(),
        }
    }
}

impl<T> Slots<T> {
    pub(crate) fn insert(&mut self, value: T) -> Key {
        let (slot, generation) = if let Some((slot, entry)) = self
            .free
            .pop()
            .and_then(|slot| self.entries.get_mut(slot).map(|entry| (slot, entry)))
        {
            entry.value = Some(value);
            (slot, entry.generation)
        } else {
            let slot = self.entries.len();
            self.entries.push(Entry {
                generation: 0,
                value: Some(value),
            });
            (slot, 0)
        };
        Key {
            owner: Arc::clone(&self.owner),
            slot,
            generation,
        }
    }

    pub(crate) fn get(&self, key: &Key) -> Option<&T> {
        if !Arc::ptr_eq(&self.owner, &key.owner) {
            return None;
        }
        self.entries
            .get(key.slot)
            .filter(|entry| entry.generation == key.generation)?
            .value
            .as_ref()
    }

    pub(crate) fn replace(&mut self, key: &Key, value: T, after: u64) -> bool {
        let Some(current) = self.entry_mut(key).and_then(|entry| entry.value.as_mut()) else {
            return false;
        };
        let old = std::mem::replace(current, value);
        self.retired.push_back((after, old));
        true
    }

    fn entry_mut(&mut self, key: &Key) -> Option<&mut Entry<T>> {
        if !Arc::ptr_eq(&self.owner, &key.owner) {
            return None;
        }
        self.entries
            .get_mut(key.slot)
            .filter(|entry| entry.generation == key.generation)
    }

    /// Invalidate the handle immediately. The caller supplies monotonically
    /// increasing retirement serials from the device's submission queue.
    pub(crate) fn retire(&mut self, key: &Key, after: u64) -> bool {
        let Some(entry) = self.entry_mut(key) else {
            return false;
        };
        let Some(value) = entry.value.take() else {
            return false;
        };
        if let Some(next) = entry.generation.checked_add(1) {
            entry.generation = next;
            self.free.push(key.slot);
        }
        self.retired.push_back((after, value));
        true
    }

    #[cfg(feature = "metal")]
    pub(crate) fn live_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.value.is_some())
            .count()
    }

    pub(crate) fn retired_count(&self) -> usize {
        self.retired.len()
    }

    pub(crate) fn collect(&mut self, completed: u64) {
        while self
            .retired
            .front()
            .is_some_and(|(fence, _)| *fence <= completed)
        {
            self.retired.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_invalidates_old_generation_but_defers_its_drop() {
        struct Resource(Arc<()>);

        let lifetime = Arc::new(());
        let mut slots = Slots::default();
        let original = slots.insert(Resource(lifetime.clone()));
        assert_eq!(Arc::strong_count(&lifetime), 2);
        assert!(slots.retire(&original, 2));
        assert_eq!(slots.retired_count(), 1);
        let replacement = slots.insert(Resource(Arc::new(())));
        assert_eq!(original.slot, replacement.slot);
        assert_eq!(original.generation + 1, replacement.generation);
        assert!(slots.get(&original).is_none());
        assert!(slots.get(&replacement).is_some());
        assert!(!slots.retire(&original, 2));
        slots.collect(1);
        assert_eq!(slots.retired_count(), 1);
        assert_eq!(Arc::strong_count(&lifetime), 2);
        slots.collect(2);
        assert_eq!(slots.retired_count(), 0);
        assert_eq!(Arc::strong_count(&lifetime), 1);
        assert!(slots.retire(&replacement, 3));
        assert_eq!(Arc::strong_count(&slots.retired.front().unwrap().1.0), 1);
    }

    #[test]
    fn replacement_preserves_handle_and_retires_old_value_at_its_fence() {
        let old = Arc::new(());
        let new = Arc::new(());
        let mut slots = Slots::default();
        let handle = slots.insert(Arc::clone(&old));

        assert!(slots.replace(&handle, Arc::clone(&new), 3));
        assert!(Arc::ptr_eq(slots.get(&handle).unwrap(), &new));
        slots.collect(2);
        assert_eq!(Arc::strong_count(&old), 2);
        slots.collect(3);
        assert_eq!(Arc::strong_count(&old), 1);

        assert!(slots.retire(&handle, 4));
        assert!(!slots.replace(&handle, Arc::clone(&old), 4));
    }

    #[test]
    fn different_owners_and_exhausted_generations_cannot_alias() {
        let mut a = Slots::default();
        let mut b = Slots::default();
        let mut first = a.insert(10);
        let foreign = b.insert(20);
        assert_ne!(first, foreign);
        assert!(!a.retire(&foreign, 0));

        a.entries.get_mut(first.slot).unwrap().generation = u64::MAX;
        first.generation = u64::MAX;
        assert!(a.retire(&first, 0));
        assert!(!a.retire(&first, 0));
        let next = a.insert(30);
        assert_ne!(first.slot, next.slot);
    }
}
