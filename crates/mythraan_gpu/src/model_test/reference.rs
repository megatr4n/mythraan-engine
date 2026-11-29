use std::collections::BTreeMap;

use super::{Failure, Id, Op, Reply, Snapshot, Spec, Width};

/// IDs track API calls and logical objects. A cache hit creates a second
/// name for the same object. Dead objects remain in the catalog for replay.
#[derive(Default)]
pub(in crate::model_test) struct Model {
    names: BTreeMap<Id, Id>,
    objects: BTreeMap<Id, (Spec, bool)>,
    pipeline_minimums: BTreeMap<Id, Width>,
    retired_after: Vec<u64>,
    submitted: u64,
    completed: u64,
    backend_idle: bool,
    lost: bool,
}

impl Model {
    pub(in crate::model_test) fn handles(&self) -> impl Iterator<Item = (Id, Spec, bool)> + '_ {
        self.names.iter().map(|(&name, &id)| {
            let (spec, live) = self.objects[&id];
            (name, spec, live)
        })
    }

    pub(in crate::model_test) fn spec(&self, name: Id) -> Spec {
        self.objects[&self.names[&name]].0
    }

    fn live(&self, name: Id) -> Result<Id, Failure> {
        let id = self.names[&name];
        let (spec, live) = self.objects[&id];
        live.then_some(id).ok_or(Failure::Invalid(spec.kind()))
    }

    /// Native completion timing is sampled from the wrapper. The oracle only
    /// accepts advances at calls that may collect and computes its own queue.
    /// With no sample, simulate backpressure on the third pending submission.
    pub(in crate::model_test) fn apply(&mut self, op: Op, completion: Option<u64>) -> Reply {
        if op == Op::Lose {
            self.lost = true;
            return Ok(None);
        }
        if self.lost {
            return Err(Failure::Lost);
        }
        match op {
            Op::Create(name, spec) => self.create(name, spec).map(Some),
            Op::Destroy(name) => {
                let id = self.names[&name];
                if self.pipeline_references(id) {
                    return Err(Failure::InUse(self.spec(name).kind()));
                }
                self.poll_and_collect(completion);
                self.live(name)?;
                self.objects.get_mut(&id).unwrap().1 = false;
                self.pipeline_minimums.remove(&id);
                self.retire(1);
                Ok(None)
            }
            Op::Reload(name, width) => {
                let shader = self.live(name)?;
                let pipelines: Vec<_> = self
                    .pipeline_minimums
                    .keys()
                    .copied()
                    .filter(|id| matches!(self.objects[id].0, Spec::Pipeline { shader: bound, .. } if bound == shader))
                    .collect();
                if pipelines
                    .iter()
                    .any(|id| width > self.pipeline_minimums[id])
                {
                    return Err(Failure::Backend);
                }
                self.objects.get_mut(&shader).unwrap().0 = Spec::Shader(width);
                for &id in &pipelines {
                    self.pipeline_minimums.insert(id, width);
                }
                self.poll_and_collect(completion);
                self.retire(1 + pipelines.len());
                Ok(None)
            }
            Op::Execute { pipeline, group } => {
                let completed =
                    completion.unwrap_or(self.completed.max(self.submitted.saturating_sub(1)));
                self.poll_and_collect(Some(completed));
                assert!(self.submitted - self.completed < 2);
                self.live(pipeline)?;
                self.check_group(group)?;
                self.submitted += 1;
                self.backend_idle = false;
                Ok(None)
            }
            Op::Complete => {
                self.backend_idle = true;
                Ok(None)
            }
            Op::Finish => {
                self.collect(self.submitted);
                Ok(None)
            }
            Op::Lose => unreachable!(),
        }
    }

    fn poll_and_collect(&mut self, observation: Option<u64>) {
        // A raw backend wait provides independent evidence of completion.
        // The next API call that polls must see all pending work as done.
        let completed = if self.backend_idle {
            self.submitted
        } else {
            observation.unwrap_or(self.completed)
        };
        self.collect(completed);
    }

    fn check_group(&self, group: Id) -> Result<(), Failure> {
        self.live(group)?;
        let Spec::Group { layout, bindings } = self.spec(group) else {
            unreachable!();
        };
        self.live(layout)?;
        for name in bindings {
            self.live(name)?;
        }
        Ok(())
    }

    fn create(&mut self, name: Id, mut spec: Spec) -> Result<Id, Failure> {
        match &mut spec {
            Spec::Group { layout, bindings } => {
                *layout = self.live(*layout)?;
                for binding in bindings {
                    *binding = self.live(*binding)?;
                }
            }
            Spec::Pipeline { shader, layout, .. } => {
                *shader = self.live(*shader)?;
                *layout = self.live(*layout)?;
            }
            _ => {}
        }
        if matches!(spec, Spec::Layout(_) | Spec::Pipeline { .. })
            && let Some((&id, _)) = self
                .objects
                .iter()
                .find(|(_, entry)| **entry == (spec, true))
        {
            self.names.insert(name, id);
            return Ok(id);
        }
        if let Spec::Pipeline { shader, .. } = spec {
            let Spec::Shader(width) = self.objects[&shader].0 else {
                unreachable!();
            };
            self.pipeline_minimums.insert(name, width);
        }
        self.names.insert(name, name);
        self.objects.insert(name, (spec, true));
        Ok(name)
    }

    fn pipeline_references(&self, id: Id) -> bool {
        self.pipeline_minimums.keys().any(|pipeline| {
            matches!(self.objects[pipeline].0, Spec::Pipeline { shader, layout, .. } if id == shader || id == layout)
        })
    }

    fn collect(&mut self, completed: u64) {
        assert!((self.completed..=self.submitted).contains(&completed));
        self.completed = completed;
        self.retired_after.retain(|&fence| fence > completed);
    }

    fn retire(&mut self, count: usize) {
        if self.completed < self.submitted {
            self.retired_after
                .extend(std::iter::repeat_n(self.submitted, count));
        }
    }

    pub(in crate::model_test) fn snapshot(&self) -> Snapshot {
        Snapshot {
            live: self
                .handles()
                .filter_map(|(id, _, live)| (live && !self.lost).then_some(id))
                .collect(),
            usable_groups: self
                .handles()
                .filter_map(|(id, spec, _)| {
                    (!self.lost
                        && matches!(spec, Spec::Group { .. })
                        && self.check_group(id).is_ok())
                    .then_some(id)
                })
                .collect(),
            retired: if self.lost {
                Err(Failure::Lost)
            } else {
                Ok(self.retired_after.len())
            },
            submitted: self.submitted,
            completed: self.completed,
        }
    }
}
