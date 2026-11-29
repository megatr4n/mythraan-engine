use std::{
    collections::BTreeMap,
    future::Future,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread,
};

use crate::{BindingKind, BindingLayout, Visibility, slots::Key};

use super::{Id, Kind, Model, Op, Reply, Snapshot, Stage, Trace};

pub(crate) trait Adapter {
    async fn apply(&mut self, op: Op) -> Reply;
    fn snapshot(&self) -> Snapshot;
}

pub(crate) async fn run(adapter: &mut impl Adapter, seed: u64, steps: usize, native: bool) {
    let mut model = Model::default();
    let mut trace = Trace::seeded(seed);
    let mut prefix = Vec::new();
    for step in 0..steps {
        let op = trace.next(&model, step, steps);
        prefix.push(op);
        let actual = adapter.apply(op).await;
        let state = adapter.snapshot();
        let expected = model.apply(op, native.then_some(state.completed));
        assert_eq!(
            actual, expected,
            "seed {seed}, step {step}, trace {prefix:?}"
        );
        assert_eq!(
            state,
            model.snapshot(),
            "seed {seed}, step {step}, trace {prefix:?}"
        );
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Handle {
    pub(crate) kind: Kind,
    pub(crate) key: Key,
}

impl Handle {
    pub(crate) fn new(kind: Kind, key: Key) -> Self {
        Self { kind, key }
    }
}

#[derive(Default)]
pub(crate) struct Handles(BTreeMap<Id, Handle>);

impl Handles {
    pub(crate) fn get(&self, id: Id) -> &Handle {
        &self.0[&id]
    }

    pub(crate) fn publish(&mut self, id: Id, handle: Handle) -> Id {
        let canonical = self
            .0
            .iter()
            .find(|&(_, old)| old == &handle)
            .map_or(id, |(&old, _)| old);
        assert!(self.0.insert(id, handle).is_none());
        canonical
    }

    pub(crate) fn live(&self, mut is_live: impl FnMut(&Handle) -> bool) -> Vec<Id> {
        self.0
            .iter()
            .filter_map(|(&id, handle)| is_live(handle).then_some(id))
            .collect()
    }
}

impl Kind {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "buffer" => Self::Buffer,
            "texture" => Self::Texture,
            "sampler" => Self::Sampler,
            "bind group layout" => Self::Layout,
            "shader" => Self::Shader,
            "bind group" => Self::Group,
            "compute pipeline" => Self::Compute,
            "render pipeline" => Self::Render,
            _ => panic!("unexpected handle kind {name}"),
        }
    }
}

pub(crate) fn layout_entries(stage: Stage) -> [BindingLayout; 3] {
    let visibility = match stage {
        Stage::Compute => Visibility::Compute,
        Stage::Render => Visibility::Graphics,
    };
    let kinds = [
        BindingKind::Uniform,
        BindingKind::Texture,
        BindingKind::Sampler,
    ];
    std::array::from_fn(|i| BindingLayout {
        binding: i as u32,
        kind: kinds[i],
        visibility,
    })
}

pub(crate) fn block_on<T>(future: impl Future<Output = T>) -> T {
    struct ThreadWake(thread::Thread);
    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}
