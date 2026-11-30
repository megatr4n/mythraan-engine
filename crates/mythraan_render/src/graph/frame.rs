use super::*;

pub(crate) const DEPTH_FORMAT: DepthFormat = DepthFormat::Depth32Float;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FrameKey {
    pub(crate) size: [u32; 2],
    pub(crate) target: ColorFormat,
    pub(crate) output: TextureUse,
}

impl FrameKey {
    pub(crate) fn replace_with<T, E>(
        self,
        current: Option<(Self, &Graph)>,
        declaration: &Graph,
        build: impl FnOnce(Self) -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        if self.size.contains(&0)
            || current
                .is_some_and(|(key, current)| key == self && current.same_declaration(declaration))
        {
            return Ok(None);
        }
        build(self).map(Some)
    }

    pub(crate) fn declare_cube(
        self,
        [vertices, indices, uniform]: [u64; 3],
        material: Option<u64>,
    ) -> Result<(Graph, Pass), GraphError> {
        let mut graph = Graph::new()?;
        let color = graph.texture(
            "color",
            Origin::Output,
            TextureDesc {
                extent: Extent::Fixed(self.size),
                format: Format::Color(self.target),
                samples: 1,
                usage: TextureUse::COLOR.also(self.output),
            },
        );
        let depth = graph.texture(
            "depth",
            Origin::Transient,
            TextureDesc {
                extent: Extent::Drawable,
                format: Format::Depth(DEPTH_FORMAT),
                samples: 1,
                usage: TextureUse::DEPTH,
            },
        );
        let mut input = |name, bytes, usage: BufferUse| {
            Access::Buffer(
                graph.buffer(
                    name,
                    Origin::Input,
                    BufferDesc {
                        bytes,
                        usage: usage.also(BufferUse::COPY_DST),
                    },
                ),
                usage,
            )
        };
        let mut reads = vec![
            input("mesh vertices", vertices, BufferUse::VERTEX),
            input("mesh indices", indices, BufferUse::INDEX),
            input("frame uniform", uniform, BufferUse::UNIFORM),
        ];
        if let Some(bytes) = material {
            reads.push(input("material uniform", bytes, BufferUse::UNIFORM));
        }
        let operation = Pass {
            name: "cube",
            reads,
            writes: vec![
                Write {
                    access: Access::Texture(color, TextureUse::COLOR),
                    load: false,
                    store: Store::Keep,
                },
                Write {
                    access: Access::Texture(depth, TextureUse::DEPTH),
                    load: false,
                    store: Store::Discard,
                },
            ],
        };
        graph.add_pass(operation.clone());
        graph.export(Access::Texture(color, self.output));
        Ok((graph, operation))
    }

    pub(crate) fn compile_cube(self, graph: &Graph, operation: &Pass) -> Result<Plan, GraphError> {
        let plan = graph.compile(self.size)?;
        let mismatch = || GraphError::InvalidOperation(operation.name);
        plan.encode_into(&mut [()], mismatch(), |pass| {
            // The indexed draw binds the cube's fixed buffer slots and clears both
            // attachments. Check resource identities, usages and attachment ops.
            (pass == operation).then_some(()).ok_or_else(mismatch)
        })?;
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(size: [u32; 2]) -> FrameKey {
        FrameKey {
            size,
            target: ColorFormat::Bgra8Srgb,
            output: TextureUse::PRESENT,
        }
    }

    #[test]
    fn rebuild_key_tracks_size_format_and_export_and_defers_zero_extent() {
        let original = window([32, 64]);
        let (graph, _) = original.declare_cube([768, 72, 224], Some(16)).unwrap();
        let unchanged = |next: FrameKey| {
            next.replace_with(Some((original, &graph)), &graph, Ok::<_, ()>)
                .unwrap()
        };
        assert_eq!(unchanged(original), None);
        assert_eq!(unchanged(window([0, 64])), None);
        for next in [
            window([64, 64]),
            window([32, 32]),
            FrameKey {
                target: ColorFormat::Rgba8Srgb,
                ..original
            },
            FrameKey {
                output: TextureUse::COPY_SRC,
                ..original
            },
        ] {
            assert_eq!(unchanged(next), Some(next));
        }
    }

    #[test]
    fn rejects_cube_declarations_that_differ_from_the_operation() {
        let key = window([32, 64]);
        let (graph, operation) = key.declare_cube([768, 72, 224], Some(16)).unwrap();
        assert!(key.compile_cube(&graph, &operation).is_ok());

        let (mut graph, operation) = key.declare_cube([768, 72, 224], Some(16)).unwrap();
        let pass = &mut graph.passes[0];
        pass.reads[0] = pass.reads[1];
        assert!(
            key.compile_cube(&graph, &operation).is_err(),
            "vertex read replaced with an index read"
        );

        let (mut graph, operation) = key.declare_cube([768, 72, 224], Some(16)).unwrap();
        let unused = graph.buffer(
            "unused uniform",
            Origin::Input,
            BufferDesc {
                bytes: 16,
                usage: BufferUse::UNIFORM,
            },
        );
        graph.passes[0]
            .reads
            .push(Access::Buffer(unused, BufferUse::UNIFORM));
        assert!(
            key.compile_cube(&graph, &operation).is_err(),
            "declared uniform is unused by the operation"
        );

        let (mut graph, operation) = key.declare_cube([768, 72, 224], Some(16)).unwrap();
        graph.passes[0].writes[1].store = Store::Keep;
        assert!(
            key.compile_cube(&graph, &operation).is_err(),
            "depth store differs from encoding"
        );
    }

    #[test]
    fn rebuild_key_tracks_graph_passes_resources_and_samples() {
        let key = window([32, 64]);
        let declare = || key.declare_cube([768, 72, 224], Some(16)).unwrap().0;
        let original = declare();
        let rebuild = |next: &Graph| {
            key.replace_with(Some((key, &original)), next, |_| Ok::<_, ()>(()))
                .unwrap()
        };
        assert_eq!(rebuild(&declare()), None);

        let mut multisampled = declare();
        let Desc::Texture(desc) = &mut multisampled.resources[1].desc else {
            panic!("depth must be a texture");
        };
        desc.samples = 4;
        assert_eq!(rebuild(&multisampled), Some(()), "sample count");

        let mut pass = declare();
        pass.passes[0].name = "changed";
        assert_eq!(rebuild(&pass), Some(()), "pass identity");

        let mut access = declare();
        access.passes[0].reads.swap(0, 1);
        assert_eq!(rebuild(&access), Some(()), "pass access");

        let (smaller, _) = key.declare_cube([736, 72, 224], Some(16)).unwrap();
        assert_eq!(rebuild(&smaller), Some(()), "buffer descriptor");

        let (debug, _) = key.declare_cube([768, 72, 192], None).unwrap();
        assert_eq!(rebuild(&debug), Some(()), "debug and lit inputs");
    }

    #[test]
    fn steady_state_uses_fixed_scratch_and_never_compiles_or_creates_again() {
        #[derive(Default)]
        struct Sink {
            plan: Option<(FrameKey, Plan)>,
            compiles: usize,
            creates: usize,
            frames: usize,
        }

        impl Sink {
            fn prepare(&mut self, key: FrameKey, graph: &Graph, operation: &Pass) {
                // Each size uses its prebuilt declaration throughout the loop.
                let current = self.plan.as_ref().map(|&(key, _)| (key, graph));
                if let Some(plan) = key
                    .replace_with(current, graph, |key| {
                        self.compiles += 1;
                        let plan = key.compile_cube(graph, operation)?;
                        self.creates += 1;
                        Ok::<_, GraphError>((key, plan))
                    })
                    .unwrap()
                {
                    self.plan = Some(plan);
                }
            }

            fn execute(&mut self, scratch: &mut [Option<&'static str>; 1]) {
                let (_, plan) = self.plan.as_ref().unwrap();
                plan.encode_into(scratch, "unexpected scratch capacity", |pass| {
                    assert_eq!(pass.reads.len(), 4);
                    assert_eq!(pass.writes.len(), 2);
                    self.frames += 1;
                    Ok(Some(pass.name))
                })
                .unwrap();
                assert_eq!(*scratch, [Some("cube")]);
            }
        }

        let mut sink = Sink::default();
        let mut scratch = [None];
        let address = scratch.as_ptr();
        let iterations = if cfg!(miri) { 100 } else { 4_096 };
        for (count, key) in [window([960, 540]), window([1280, 720])]
            .into_iter()
            .enumerate()
        {
            let (graph, operation) = key.declare_cube([768, 72, 224], Some(16)).unwrap();
            sink.prepare(key, &graph, &operation);
            for _ in 0..iterations {
                sink.prepare(key, &graph, &operation);
                sink.execute(&mut scratch);
                assert_eq!(scratch.as_ptr(), address);
                assert_eq!((sink.compiles, sink.creates), (count + 1, count + 1));
            }
        }
        assert_eq!(sink.frames, 2 * iterations);
    }
}
