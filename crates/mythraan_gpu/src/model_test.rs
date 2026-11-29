pub(crate) mod adapter;
mod fake;
mod reference;
mod trace;

use reference::Model;
use trace::{PREFIX, Trace};

pub(super) type Id = usize;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Stage {
    Compute,
    Render,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Width {
    Scalar,
    Vector,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Kind {
    Buffer,
    Texture,
    Sampler,
    Layout,
    Shader,
    Group,
    Compute,
    Render,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Spec {
    Buffer,
    Texture,
    Sampler,
    Layout(Stage),
    Shader(Width),
    Group {
        layout: Id,
        bindings: [Id; 3],
    },
    Pipeline {
        stage: Stage,
        shader: Id,
        layout: Id,
    },
}

impl Spec {
    pub(super) fn kind(self) -> Kind {
        match self {
            Self::Buffer => Kind::Buffer,
            Self::Texture => Kind::Texture,
            Self::Sampler => Kind::Sampler,
            Self::Layout(_) => Kind::Layout,
            Self::Shader(_) => Kind::Shader,
            Self::Group { .. } => Kind::Group,
            Self::Pipeline {
                stage: Stage::Compute,
                ..
            } => Kind::Compute,
            Self::Pipeline {
                stage: Stage::Render,
                ..
            } => Kind::Render,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Op {
    Create(Id, Spec),
    Destroy(Id),
    Reload(Id, Width),
    Execute { pipeline: Id, group: Id },
    // Drain the backend queue without updating the wrapper's completion serial.
    Complete,
    Finish,
    Lose,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Failure {
    Invalid(Kind),
    InUse(Kind),
    Backend,
    Lost,
    LossNotLatched,
}

pub(super) type Reply = Result<Option<Id>, Failure>;

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Snapshot {
    pub(super) live: Vec<Id>,
    pub(super) usable_groups: Vec<Id>,
    pub(super) retired: Result<usize, Failure>,
    pub(super) submitted: u64,
    pub(super) completed: u64,
}

#[test]
fn reference_trace_exercises_aliases_live_dependencies_and_rollback() {
    let mut model = Model::default();
    let mut trace = Trace::seeded(17);
    for step in 0..48 {
        let op = trace.next(&model, step, 48);
        let reply = model.apply(op, None);
        match step {
            10 => assert_eq!(reply, Ok(Some(3))),
            11 => assert_eq!(reply, Ok(Some(8))),
            12 => assert_eq!(reply, Err(Failure::InUse(Kind::Layout))),
            16 => assert_eq!(model.snapshot().retired, Ok(3)),
            17 => assert_eq!(reply, Err(Failure::Backend)),
            18 | 19 => assert_eq!(reply, Ok(None)),
            20 => {
                let state = model.snapshot();
                assert!(state.completed < state.submitted);
            }
            21 => {
                let state = model.snapshot();
                assert_eq!(state.completed, state.submitted);
                assert_eq!(state.retired, Ok(0));
            }
            23 => assert_eq!(reply, Err(Failure::Invalid(Kind::Sampler))),
            27 => assert_eq!(reply, Err(Failure::Invalid(Kind::Compute))),
            31 => assert_eq!(model.snapshot().retired, Ok(0)),
            41 => assert!(model.snapshot().live.is_empty()),
            42..=46 => assert_eq!(reply, Err(Failure::Lost)),
            _ => {}
        }
    }
    assert_eq!(PREFIX.len(), 32);
}
