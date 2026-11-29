use super::{Id, Kind, Model, Op, Spec, Stage, Width};
use Op::{Complete, Create, Destroy, Execute, Finish, Reload};
use Spec::{Buffer, Group, Layout, Pipeline, Sampler, Shader, Texture};
use Stage::{Compute, Render};
use Width::{Scalar, Vector};

// Start each sequence with both pipeline kinds and their overlapping
// dependencies. Exercise cache aliases, rollback and stale dependencies
// even in the short Miri and Metal runs.
pub(in crate::model_test) const PREFIX: &[Op] = &[
    Create(0, Buffer),
    Create(1, Texture),
    Create(2, Sampler),
    Create(3, Layout(Compute)),
    Create(4, Layout(Render)),
    Create(5, Shader(Vector)),
    Create(
        6,
        Group {
            layout: 3,
            bindings: [0, 1, 2],
        },
    ),
    Create(
        7,
        Group {
            layout: 4,
            bindings: [0, 1, 2],
        },
    ),
    Create(
        8,
        Pipeline {
            stage: Compute,
            shader: 5,
            layout: 3,
        },
    ),
    Create(
        9,
        Pipeline {
            stage: Render,
            shader: 5,
            layout: 4,
        },
    ),
    Create(10, Layout(Compute)),
    Create(
        11,
        Pipeline {
            stage: Compute,
            shader: 5,
            layout: 10,
        },
    ),
    Destroy(10),
    Destroy(5),
    Execute {
        pipeline: 11,
        group: 6,
    },
    Execute {
        pipeline: 9,
        group: 7,
    },
    Reload(5, Scalar),
    Reload(5, Vector),
    Execute {
        pipeline: 8,
        group: 6,
    },
    Execute {
        pipeline: 9,
        group: 7,
    },
    Complete,
    Destroy(2),
    Create(21, Sampler),
    Execute {
        pipeline: 9,
        group: 7,
    },
    Create(
        23,
        Group {
            layout: 4,
            bindings: [0, 1, 21],
        },
    ),
    Execute {
        pipeline: 9,
        group: 23,
    },
    Destroy(11),
    Execute {
        pipeline: 8,
        group: 6,
    },
    Destroy(3),
    Create(28, Layout(Compute)),
    Destroy(6),
    Finish,
];

pub(in crate::model_test) struct Trace(u64);

impl Trace {
    pub(in crate::model_test) fn seeded(seed: u64) -> Self {
        Self(0xd5ba_3d6a_6a2d_879f ^ seed)
    }

    fn sample(&mut self, size: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % size as u64) as usize
    }

    fn choose(&mut self, model: &Model, predicate: impl Fn(Spec) -> bool) -> Option<Id> {
        let prefer_live = self.sample(4) != 0;
        let handles: Vec<_> = model
            .handles()
            .filter(|&(_, spec, _)| predicate(spec))
            .collect();
        let live: Vec<_> = handles.iter().filter(|&&(_, _, live)| live).collect();
        if prefer_live && !live.is_empty() {
            Some(live[self.sample(live.len())].0)
        } else if !handles.is_empty() {
            Some(handles[self.sample(handles.len())].0)
        } else {
            None
        }
    }

    pub(in crate::model_test) fn next(&mut self, model: &Model, step: usize, len: usize) -> Op {
        if let Some(&op) = PREFIX.get(step) {
            return op;
        }
        if step == len - 7 {
            return Op::Lose;
        }
        if step > len - 7 {
            return [
                Create(step, Buffer),
                Destroy(5),
                Reload(5, Scalar),
                Execute {
                    pipeline: 9,
                    group: 23,
                },
                Finish,
                Op::Lose,
            ][step - (len - 6)];
        }

        let stage = [Compute, Render][self.sample(2)];
        let width = [Scalar, Vector][self.sample(2)];
        let layout = |spec| spec == Layout(stage);
        let shader = |spec: Spec| spec.kind() == Kind::Shader;
        let pipeline = |spec| matches!(spec, Pipeline { stage: s, .. } if s == stage);
        let group = |spec| matches!(spec, Group { layout: id, .. } if layout(model.spec(id)));

        match self.sample(16) {
            0 => Create(step, Buffer),
            1 => Create(step, Texture),
            2 => Create(step, Sampler),
            3 => Create(step, Layout(stage)),
            4 => Create(step, Shader(width)),
            5 | 6 => Create(
                step,
                Group {
                    layout: self.choose(model, layout).unwrap(),
                    bindings: [Buffer, Texture, Sampler]
                        .map(|kind| self.choose(model, |spec| spec == kind).unwrap()),
                },
            ),
            7 | 8 => Create(
                step,
                Pipeline {
                    stage,
                    shader: self.choose(model, shader).unwrap(),
                    layout: self.choose(model, layout).unwrap(),
                },
            ),
            9..=11 => Destroy(self.choose(model, |_| true).unwrap()),
            12 => Reload(self.choose(model, shader).unwrap(), width),
            13 | 14 => Execute {
                pipeline: self.choose(model, pipeline).unwrap(),
                group: self.choose(model, group).unwrap(),
            },
            _ => Finish,
        }
    }
}
