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

#[test]
fn scene_scopes_retire_at_the_latest_submission_without_accumulating() {
    use crate::{resource_scope::DropQueue, slots::Slots};

    let dropped = DropQueue::default();
    let other = DropQueue::default();
    let mut slots = Slots::default();
    let lifetime = std::sync::Arc::new(());
    let mut previous = Vec::new();
    let mut fence = 0;
    for resources in [3, 7, 4, 9, 5] {
        let mut scene = dropped.scope();
        assert!(dropped.owns(&scene));
        assert!(!other.owns(&scene));
        let handles: Vec<_> = (0..resources)
            .map(|_| {
                let handle = slots.insert(lifetime.clone());
                scene.track(handle.clone());
                handle
            })
            .collect();
        assert!(previous.iter().all(|handle| slots.get(handle).is_none()));
        fence += 1;
        drop(scene);
        for scope in dropped.take() {
            for handle in scope.into_iter().rev() {
                assert!(slots.retire(&handle, fence));
            }
        }
        assert!(handles.iter().all(|handle| slots.get(handle).is_none()));
        assert_eq!(slots.retired_count(), resources);
        slots.collect(fence - 1);
        assert_eq!(std::sync::Arc::strong_count(&lifetime), 1 + resources);
        slots.collect(fence);
        assert_eq!(std::sync::Arc::strong_count(&lifetime), 1);
        assert_eq!(slots.retired_count(), 0);
        previous = handles;
    }
}
