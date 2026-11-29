use super::*;
use std::ops::RangeInclusive;

#[derive(Debug)]
pub(crate) struct LiveResource {
    pub(crate) resource: Resource,
    pub(crate) uses: RangeInclusive<usize>,
}

#[derive(Debug)]
pub(crate) struct Plan {
    passes: Box<[Pass]>,
    resources: Box<[Option<LiveResource>]>,
}

impl Plan {
    pub(crate) fn resource_at(&self, access: Access, pass: usize) -> Option<&Resource> {
        let live = self.resources.get(access.index())?.as_ref()?;
        live.uses.contains(&pass).then_some(&live.resource)
    }

    pub(crate) fn visit<E>(
        &self,
        mut encode: impl FnMut(usize, &Pass) -> Result<(), E>,
    ) -> Result<(), E> {
        for (index, pass) in self.passes.iter().enumerate() {
            encode(index, pass)?;
        }
        Ok(())
    }
}

impl Graph {
    pub(crate) fn compile(self, drawable: [u32; 2]) -> Result<Plan, GraphError> {
        let schedule = self.schedule(drawable)?;
        let mut live = vec![false; self.passes.len()];
        for root in schedule.roots {
            live[root] = true;
        }
        for &index in schedule.order.iter().rev() {
            if live[index] {
                for &dependency in &schedule.dependencies[index] {
                    live[dependency] = true;
                }
            }
        }

        let mut passes: Vec<_> = self.passes.into_iter().map(Some).collect();
        let passes: Box<[Pass]> = schedule
            .order
            .into_iter()
            .filter(|&index| live[index])
            .filter_map(|index| passes[index].take())
            .collect();
        let mut resources: Vec<Option<LiveResource>> =
            self.resources.iter().map(|_| None).collect();
        let mut record = |access: Access, index| {
            let slot = &mut resources[access.index()];
            match slot {
                Some(live) => live.uses = *live.uses.start()..=index,
                None => {
                    *slot = Some(LiveResource {
                        resource: self.resources[access.index()],
                        uses: index..=index,
                    })
                }
            }
        };
        for (index, pass) in passes.iter().enumerate() {
            for access in pass
                .reads
                .iter()
                .copied()
                .chain(pass.writes.iter().map(|w| w.access))
            {
                record(access, index);
            }
        }
        for export in self.exports {
            record(export, passes.len());
        }
        Ok(Plan {
            passes,
            resources: resources.into_boxed_slice(),
        })
    }
}
