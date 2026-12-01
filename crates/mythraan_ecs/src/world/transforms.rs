use std::any::TypeId;
use std::mem;

use mythraan_math::transform::{GlobalTransform, Transform};

use super::World;
use crate::{Entity, WorldInsertError};

type Pending = (Entity, GlobalTransform, bool);

#[cfg(test)]
#[path = "transforms_tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct TransformPropagation {
    pending: Vec<Pending>,
    last_tick: u64,
    locals_dirty: bool,
    pub(super) rebuild: bool,
    pub(super) flat_cache_complete: bool,
}

impl TransformPropagation {
    pub(super) fn invalidate(&mut self, id: TypeId) {
        self.locals_dirty |= id == TypeId::of::<Transform>();
        self.rebuild |= id == TypeId::of::<GlobalTransform>();
    }
}

impl World {
    /// Updates the world-space transforms derived from local transforms.
    ///
    /// Call at a sync point after editing local transforms and parent links.
    /// Entities without a local transform forward their parent's transform.
    /// Clean passes reuse the cached world-space transforms.
    ///
    /// # Errors
    /// Returns an error if a derived component cannot be stored.
    pub fn propagate_transforms(&mut self) -> Result<(), WorldInsertError> {
        self.propagate_transforms_using(true)
    }

    #[cfg(test)]
    fn propagate_transforms_full(&mut self) -> Result<(), WorldInsertError> {
        self.propagate_transforms_using(false)
    }

    fn propagate_transforms_using(&mut self, allow_flat: bool) -> Result<(), WorldInsertError> {
        if !self.transforms.locals_dirty
            && !self.transforms.rebuild
            && self.hierarchy.dirty_subtrees.is_empty()
        {
            return Ok(());
        }
        let mut pending = mem::take(&mut self.transforms.pending);
        let flat = self.hierarchy.is_flat();
        let result = if allow_flat
            && flat
            && self.transforms.flat_cache_complete
            && !self.transforms.rebuild
            && self.hierarchy.dirty_subtrees.is_empty()
            && self.update_flat_transforms(&mut pending)
        {
            Ok(())
        } else {
            pending.clear();
            self.update_dirty_transforms(&mut pending)
        };
        pending.clear();
        self.transforms.pending = pending;
        if result.is_ok() {
            self.transforms.last_tick = self.change_tick();
            self.transforms.locals_dirty = false;
            self.transforms.rebuild = false;
            self.transforms.flat_cache_complete = flat;
            self.hierarchy.dirty_subtrees.clear();
        }
        result
    }

    // Keep the dense loop separate so adding it does not displace the
    // hierarchy traversal from the propagation caller's inline budget.
    #[inline(never)]
    fn update_flat_transforms(&mut self, pending: &mut Vec<Pending>) -> bool {
        let Some(locals) = self.storage::<Transform>() else {
            return true;
        };
        let (index, ticks, values) = locals.query_parts_ref();
        let Some(cached) = self
            .storage::<GlobalTransform>()
            .filter(|_| ticks.len() == values.len())
        else {
            return false;
        };
        let checkpoint = self.transforms.last_tick;
        // A successful flat pass established the cache. Later local insertions
        // have ticks at or after its checkpoint. Removing a GlobalTransform
        // explicitly requests a rebuild. Keep the full traversal's reverse
        // order for actual writes, including when an insertion fails.
        for (row, tick) in ticks.iter().enumerate().rev() {
            if tick.changed() < checkpoint {
                continue;
            }
            let entity = index.entities()[row];
            let Some(cached) = cached.get(entity) else {
                // If the cache needs a structural write, use the full pass
                // and its existing insertion and error handling.
                return false;
            };
            let global = GlobalTransform::IDENTITY.compose(values[row].into());
            if *cached != global {
                pending.push((entity, global, false));
            }
        }
        for &(entity, global, _) in pending.iter() {
            let Some(cached) = self.get_mut::<GlobalTransform>(entity) else {
                return false;
            };
            *cached = global;
        }
        true
    }

    // This loop was inlined before the flat path was split out. Retain
    // that code shape for the measured hierarchy workloads.
    #[inline(always)]
    fn update_dirty_transforms(
        &mut self,
        pending: &mut Vec<Pending>,
    ) -> Result<(), WorldInsertError> {
        let rebuild = self.transforms.rebuild;
        let checkpoint = self.transforms.last_tick;
        let Some(locals) = self
            .storage::<Transform>()
            .filter(|storage| !storage.is_empty())
        else {
            return Ok(());
        };
        let standalone = locals
            .entities()
            .iter()
            .copied()
            .filter(|&entity| self.parent(entity).is_none() && self.children(entity).is_none());
        pending.extend(
            self.hierarchy
                .roots()
                .chain(standalone)
                .map(|entity| (entity, GlobalTransform::IDENTITY, rebuild)),
        );

        while let Some((entity, parent, mut dirty)) = pending.pop() {
            dirty |= self.hierarchy.dirty_subtrees.contains(&entity);
            let mut global = parent;
            if let Some((&local, tick)) = self
                .storage::<Transform>()
                .and_then(|storage| storage.get_with_change_tick(entity))
            {
                let cached = self.get::<GlobalTransform>(entity).copied();
                // Include the last pass's tick because several passes can share one tick.
                if let Some(cached) = cached
                    && !dirty
                    && tick < checkpoint
                {
                    global = cached;
                } else {
                    global = parent.compose(local.into());
                    if cached != Some(global) {
                        self.insert(entity, global)?;
                        dirty = true;
                    }
                }
            }
            if let Some(children) = self.children(entity) {
                pending.extend(
                    children
                        .as_slice()
                        .iter()
                        .map(|&child| (child, global, dirty)),
                );
            }
        }
        Ok(())
    }
}
