use std::collections::BTreeMap;

/// Minimum buffer sizes for the bindings used by a pipeline's entry points.
#[derive(Clone, Default)]
pub(crate) struct BufferSizes(BTreeMap<(u32, u32), u32>);

impl BufferSizes {
    pub(crate) fn include(&mut self, group: u32, binding: u32, size: u32) {
        let minimum = self.0.entry((group, binding)).or_default();
        *minimum = (*minimum).max(size);
    }

    pub(crate) fn include_stage(&mut self, stage: &Self) {
        for (&(group, binding), &size) in &stage.0 {
            self.include(group, binding, size);
        }
    }

    pub(crate) fn increase_over(&self, original: &Self) -> Option<((u32, u32), u32, u32)> {
        self.0.iter().find_map(|(&binding, &size)| {
            let prior_size = original.0.get(&binding).copied().unwrap_or(0);
            (size > prior_size).then_some((binding, prior_size, size))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_minimum_is_the_maximum_across_active_stages() {
        let mut vertex = BufferSizes::default();
        vertex.include(0, 1, 16);
        let mut fragment = BufferSizes::default();
        fragment.include(0, 1, 32);
        fragment.include(1, 1, 4);

        let mut pipeline = BufferSizes::default();
        pipeline.include_stage(&vertex);
        pipeline.include_stage(&fragment);
        pipeline.include_stage(&vertex);
        assert_eq!(pipeline.increase_over(&vertex), Some(((0, 1), 16, 32)));
        assert_eq!(fragment.increase_over(&pipeline), None);
    }

    #[test]
    fn replacement_may_remove_or_shrink_a_requirement() {
        let mut original = BufferSizes::default();
        original.include(2, 3, 16);

        let empty = BufferSizes::default();
        assert_eq!(empty.increase_over(&original), None);
        let mut smaller = BufferSizes::default();
        smaller.include(2, 3, 4);
        assert_eq!(smaller.increase_over(&original), None);
        assert_eq!(original.increase_over(&original), None);
        assert_eq!(original.increase_over(&smaller), Some(((2, 3), 4, 16)));
    }

    #[test]
    fn a_new_group_or_binding_has_no_guaranteed_minimum() {
        let mut original = BufferSizes::default();
        original.include(0, 0, 64);

        for (group, binding) in [(1, 0), (0, 1)] {
            let mut moved = BufferSizes::default();
            moved.include(group, binding, 4);
            assert_eq!(
                moved.increase_over(&original),
                Some(((group, binding), 0, 4))
            );
        }
    }
}
