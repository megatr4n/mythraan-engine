use crate::{
    bind_group_dependencies::{BindGroupDependencies, BoundResource},
    cache::{Cache, LayoutKey},
    device_status::{DeviceStatus, DeviceStatusError},
    shader_interface::BufferSizes,
    slots::{Key, Slots},
    submissions::Submissions,
};

use super::{
    Failure, Id, Kind, Op, Reply, Snapshot, Spec, Stage, Width,
    adapter::{Adapter, Handle, Handles, block_on, layout_entries, run},
};

enum Object {
    Plain,
    Shader(Width),
    Group(BindGroupDependencies),
    Pipeline(BufferSizes),
}

impl Kind {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Default)]
struct Fake {
    handles: Handles,
    slots: [Slots<Object>; 8],
    layouts: Cache<LayoutKey, Key>,
    pipelines: Cache<(Kind, Key, Key), Key>,
    queue: Submissions<()>,
    backend_idle: bool,
    status: DeviceStatus,
}

impl Fake {
    fn get(&self, handle: &Handle) -> Result<&Object, Failure> {
        self.slots[handle.kind.index()]
            .get(&handle.key)
            .ok_or(Failure::Invalid(handle.kind))
    }

    fn layout_key(stage: Stage) -> LayoutKey {
        LayoutKey::new(&layout_entries(stage)).unwrap()
    }

    fn create(&mut self, spec: Spec) -> Result<Handle, Failure> {
        let kind = spec.kind();
        let value = match spec {
            Spec::Layout(stage) => {
                if let Some(key) = self.layouts.get(&Self::layout_key(stage)) {
                    return Ok(Handle::new(kind, key.clone()));
                }
                Object::Plain
            }
            Spec::Group { layout, bindings } => {
                let layout = self.handles.get(layout);
                self.get(layout)?;
                let [buffer, texture, sampler] = bindings.map(|name| self.handles.get(name));
                for handle in [buffer, texture, sampler] {
                    self.get(handle)?;
                }
                Object::Group(BindGroupDependencies {
                    layout: layout.key.clone(),
                    resources: [
                        BoundResource::Buffer(buffer.key.clone()),
                        BoundResource::Texture(texture.key.clone()),
                        BoundResource::Sampler(sampler.key.clone()),
                    ]
                    .into(),
                })
            }
            Spec::Pipeline { shader, layout, .. } => {
                let shader = self.handles.get(shader);
                let layout = self.handles.get(layout);
                let Object::Shader(width) = self.get(shader)? else {
                    unreachable!()
                };
                self.get(layout)?;
                if let Some(key) =
                    self.pipelines
                        .get(&(kind, shader.key.clone(), layout.key.clone()))
                {
                    return Ok(Handle::new(kind, key.clone()));
                }
                Object::Pipeline(sizes(*width))
            }
            Spec::Shader(width) => Object::Shader(width),
            _ => Object::Plain,
        };
        let key = self.slots[kind.index()].insert(value);
        match spec {
            Spec::Layout(stage) => self.layouts.insert(Self::layout_key(stage), key.clone()),
            Spec::Pipeline { shader, layout, .. } => {
                self.pipelines.insert(
                    (
                        kind,
                        self.handles.get(shader).key.clone(),
                        self.handles.get(layout).key.clone(),
                    ),
                    key.clone(),
                );
            }
            _ => {}
        }
        Ok(Handle::new(kind, key))
    }

    fn retire(&mut self, handle: Handle) -> Result<(), Failure> {
        let kind = handle.kind;
        if self.pipelines.entries().any(|((_, shader, layout), _)| {
            (kind == Kind::Shader && shader == &handle.key)
                || (kind == Kind::Layout && layout == &handle.key)
        }) {
            return Err(Failure::InUse(kind));
        }

        self.refresh_completion();
        let retired = self.slots[kind.index()].retire(&handle.key, self.queue.latest());
        self.collect();
        if retired {
            self.layouts.remove_value(&handle.key);
            self.pipelines.remove_value(&handle.key);
            Ok(())
        } else {
            Err(Failure::Invalid(kind))
        }
    }

    fn reload(&mut self, shader: &Handle, width: Width) -> Result<(), Failure> {
        self.get(shader)?;
        let targets: Vec<_> = self
            .pipelines
            .entries()
            .filter(|((_, bound, _), _)| bound == &shader.key)
            .map(|((kind, _, _), key)| Handle::new(*kind, key.clone()))
            .collect();

        for target in &targets {
            let Object::Pipeline(minimums) = self.get(target)? else {
                unreachable!()
            };
            if sizes(width).increase_over(minimums).is_some() {
                return Err(Failure::Backend);
            }
        }

        self.refresh_completion();
        let fence = self.queue.latest();
        assert!(self.slots[Kind::Shader.index()].replace(
            &shader.key,
            Object::Shader(width),
            fence
        ));
        for target in targets {
            let replacement = Object::Pipeline(sizes(width));
            assert!(self.slots[target.kind.index()].replace(&target.key, replacement, fence));
        }
        self.collect();
        Ok(())
    }

    fn execute(&mut self, pipeline: Id, group: Id) -> Result<(), Failure> {
        self.refresh_completion();
        if self.queue.full().is_some() {
            self.queue.finish_oldest();
        }
        self.collect();
        self.get(self.handles.get(pipeline))?;
        self.check_group(self.handles.get(group))?;
        self.queue.record(self.queue.next().unwrap(), ());
        self.backend_idle = false;
        Ok(())
    }

    fn refresh_completion(&mut self) {
        if self.backend_idle {
            self.queue.finish_all();
        }
    }

    fn check_group(&self, handle: &Handle) -> Result<(), Failure> {
        let Object::Group(group) = self.get(handle)? else {
            unreachable!()
        };
        group
            .validate(
                &self.slots[Kind::Layout.index()],
                &self.slots[Kind::Buffer.index()],
                &self.slots[Kind::Texture.index()],
                &self.slots[Kind::Sampler.index()],
                &Slots::<()>::default(),
            )
            .map_err(|kind| Failure::Invalid(Kind::from_name(kind)))
    }

    fn collect(&mut self) {
        for slots in &mut self.slots {
            slots.collect(self.queue.completed());
        }
    }
}

fn sizes(width: Width) -> BufferSizes {
    let mut value = BufferSizes::default();
    value.include(
        0,
        0,
        match width {
            Width::Scalar => 4,
            Width::Vector => 16,
        },
    );
    value
}

impl Adapter for Fake {
    async fn apply(&mut self, op: Op) -> Reply {
        if op == Op::Lose {
            // Observe the latch at backend entry, when a callback or another
            // thread can already see the device being destroyed.
            let mut reply = Ok(None);
            self.status.destroy(|| {
                if self.status.check() != Err(DeviceStatusError::Lost) {
                    reply = Err(Failure::LossNotLatched);
                }
            });
            return reply;
        }
        self.status.check().map_err(|_| Failure::Lost)?;
        match op {
            Op::Create(id, spec) => {
                let handle = self.create(spec)?;
                return Ok(Some(self.handles.publish(id, handle)));
            }
            Op::Destroy(id) => self.retire(self.handles.get(id).clone())?,
            Op::Reload(id, width) => self.reload(&self.handles.get(id).clone(), width)?,
            Op::Execute { pipeline, group } => self.execute(pipeline, group)?,
            Op::Complete => self.backend_idle = true,
            Op::Finish => {
                self.queue.finish_all();
                self.collect();
            }
            Op::Lose => unreachable!(),
        }
        Ok(None)
    }

    fn snapshot(&self) -> Snapshot {
        let lost = self.status.is_lost();
        Snapshot {
            live: self
                .handles
                .live(|handle| !lost && self.get(handle).is_ok()),
            usable_groups: self.handles.live(|handle| {
                !lost && handle.kind == Kind::Group && self.check_group(handle).is_ok()
            }),
            retired: if lost {
                Err(Failure::Lost)
            } else {
                Ok(self.slots.iter().map(Slots::retired_count).sum())
            },
            submitted: self.queue.latest(),
            completed: self.queue.completed(),
        }
    }
}

#[test]
fn generated_sequences_match_with_simulated_completion() {
    let (seeds, steps) = if cfg!(miri) { (3, 60) } else { (192, 96) };
    block_on(async {
        for seed in 0..seeds {
            run(&mut Fake::default(), seed, steps, false).await;
        }
    });
}
