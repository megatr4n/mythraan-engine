use super::*;

const SIZE: [u32; 2] = [960, 540];

#[test]
fn plan_traversal_avoids_heap_constructors() {
    let source = include_str!("traversal.rs");
    let heap_operations = [
        "Box",
        "Vec",
        "VecDeque",
        "String",
        "Arc",
        "Rc",
        "HashMap",
        "HashSet",
        "BTreeMap",
        "BTreeSet",
        "vec",
        "format",
        "collect",
        "to_vec",
        "to_owned",
        "to_string",
        "into_boxed_slice",
        "reserve",
        "try_reserve",
        "alloc",
        "realloc",
    ];
    for token in
        source.split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
    {
        assert!(
            !heap_operations.contains(&token),
            "heap operation in plan traversal: {token}"
        );
    }
}

fn color(graph: &mut Graph, name: &'static str, origin: Origin, usage: TextureUse) -> TextureId {
    graph.texture(
        name,
        origin,
        TextureDesc {
            extent: Extent::Drawable,
            format: Format::Color(ColorFormat::Rgba8Srgb),
            samples: 1,
            usage: TextureUse::COLOR.also(usage),
        },
    )
}

fn depth(graph: &mut Graph, name: &'static str, extent: Extent) -> TextureId {
    graph.texture(
        name,
        Origin::Transient,
        TextureDesc {
            extent,
            format: Format::Depth(DepthFormat::Depth32Float),
            samples: 1,
            usage: TextureUse::DEPTH.also(TextureUse::SAMPLED),
        },
    )
}

fn read(texture: TextureId) -> Access {
    Access::Texture(texture, TextureUse::SAMPLED)
}

fn write(texture: TextureId, usage: TextureUse, store: Store) -> Write {
    Write {
        access: Access::Texture(texture, usage),
        load: false,
        store,
    }
}

fn add(graph: &mut Graph, name: &'static str, reads: &[Access], writes: &[Write]) {
    graph.add_pass(Pass {
        name,
        reads: reads.to_vec(),
        writes: writes.to_vec(),
    });
}

#[test]
fn orders_shadow_before_main_and_deduplicates_dependencies() {
    let mut graph = Graph::new().unwrap();
    let output = color(&mut graph, "window", Origin::Output, TextureUse::PRESENT);
    let shadow = depth(&mut graph, "shadow map", Extent::Fixed([512; 2]));
    let extra = graph.buffer(
        "shadow metadata",
        Origin::Transient,
        BufferDesc {
            bytes: 16,
            usage: BufferUse::UNIFORM.also(BufferUse::COPY_DST),
        },
    );
    let vertices = graph.buffer(
        "vertices",
        Origin::Input,
        BufferDesc {
            bytes: 128,
            usage: BufferUse::VERTEX,
        },
    );
    add(
        &mut graph,
        "main",
        &[
            read(shadow),
            Access::Buffer(extra, BufferUse::UNIFORM),
            Access::Buffer(vertices, BufferUse::VERTEX),
        ],
        &[write(output, TextureUse::COLOR, Store::Keep)],
    );
    add(
        &mut graph,
        "shadow",
        &[],
        &[
            write(shadow, TextureUse::DEPTH, Store::Keep),
            Write {
                access: Access::Buffer(extra, BufferUse::COPY_DST),
                load: false,
                store: Store::Keep,
            },
        ],
    );
    graph.export(Access::Texture(output, TextureUse::PRESENT));

    let schedule = graph.schedule(SIZE).unwrap();
    assert_eq!(schedule.order, [1, 0]);
    assert_eq!(schedule.dependencies, [vec![1], vec![]]);
    assert_eq!(schedule.roots, [0]);
}

#[test]
fn rejects_cycles_even_without_exports() {
    let mut graph = Graph::new().unwrap();
    let a = depth(&mut graph, "a", Extent::Drawable);
    let b = depth(&mut graph, "b", Extent::Drawable);
    add(
        &mut graph,
        "first",
        &[read(b)],
        &[write(a, TextureUse::DEPTH, Store::Keep)],
    );
    add(
        &mut graph,
        "second",
        &[read(a)],
        &[write(b, TextureUse::DEPTH, Store::Keep)],
    );
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::Cycle(vec!["first", "second"]))
    );
}

#[test]
fn rejects_multiple_writers_during_validation() {
    let mut graph = Graph::new().unwrap();
    let target = depth(&mut graph, "depth", Extent::Drawable);
    for name in ["prepass", "main"] {
        add(
            &mut graph,
            name,
            &[],
            &[write(target, TextureUse::DEPTH, Store::Keep)],
        );
    }
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::MultipleWriters("depth"))
    );
}

#[test]
fn rejects_reads_of_uninitialized_discarded_and_in_place_outputs() {
    let mut graph = Graph::new().unwrap();
    let target = depth(&mut graph, "depth", Extent::Drawable);
    add(&mut graph, "reader", &[read(target)], &[]);
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::Uninitialized("depth"))
    );
    add(
        &mut graph,
        "writer",
        &[],
        &[write(target, TextureUse::DEPTH, Store::Discard)],
    );
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::Discarded("depth"))
    );
    graph.passes.pop();
    graph.passes[0]
        .writes
        .push(write(target, TextureUse::DEPTH, Store::Keep));
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::InPlace("depth"))
    );
}

#[test]
fn rejects_invalid_ids_accesses_and_attachment_sizes() {
    let mut graph = Graph::new().unwrap();
    let missing = TextureId(1, graph.id);
    add(&mut graph, "bad", &[read(missing)], &[]);
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::InvalidResource(1))
    );
    graph.passes.clear();
    let input = color(&mut graph, "input", Origin::Input, TextureUse::COPY_SRC);
    add(&mut graph, "bad", &[read(input)], &[]);
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::InvalidAccess("input"))
    );
    graph.passes.clear();
    add(
        &mut graph,
        "bad",
        &[],
        &[write(input, TextureUse::COLOR, Store::Keep)],
    );
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::WritesInput("input"))
    );
    graph.passes.clear();
    graph.export(Access::Texture(input, TextureUse::COPY_SRC));
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::InvalidExport("input"))
    );
    graph.exports.clear();
    let target = color(&mut graph, "target", Origin::Output, TextureUse::PRESENT);
    let z = depth(&mut graph, "depth", Extent::Fixed([16; 2]));
    add(
        &mut graph,
        "bad",
        &[],
        &[
            write(target, TextureUse::COLOR, Store::Keep),
            write(z, TextureUse::DEPTH, Store::Discard),
        ],
    );
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::InvalidAttachments("bad"))
    );
    assert_eq!(
        graph.schedule([0, 540]).err(),
        Some(GraphError::InvalidDescriptor("input"))
    );
}

#[test]
fn culls_unused_depth_and_tracks_shadow_main_and_present_uses() {
    let mut graph = Graph::new().unwrap();
    let output = color(&mut graph, "window", Origin::Output, TextureUse::PRESENT);
    let shadow = depth(&mut graph, "shadow", Extent::Fixed([512; 2]));
    let unused = depth(&mut graph, "culled depth", Extent::Fixed([128; 2]));
    add(
        &mut graph,
        "main",
        &[read(shadow)],
        &[write(output, TextureUse::COLOR, Store::Keep)],
    );
    add(
        &mut graph,
        "unused",
        &[],
        &[write(unused, TextureUse::DEPTH, Store::Discard)],
    );
    add(
        &mut graph,
        "shadow",
        &[],
        &[write(shadow, TextureUse::DEPTH, Store::Keep)],
    );
    let present = Access::Texture(output, TextureUse::PRESENT);
    graph.export(present);
    let plan = graph.compile(SIZE).unwrap();
    let mut visits = Vec::new();
    plan.visit(|index, pass| {
        visits.push((index, pass.name));
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(visits, [(0, "shadow"), (1, "main")]);
    let mut commands = [""; 2];
    plan.encode_into(&mut commands, "wrong capacity", |pass| Ok(pass.name))
        .unwrap();
    assert_eq!(commands, ["shadow", "main"]);
    assert_eq!(
        plan.encode_into(&mut commands[..1], "wrong capacity", |_| panic!(
            "encoded partial plan"
        )),
        Err("wrong capacity")
    );
    for pass in 0..=1 {
        assert_eq!(plan.resource_at(read(shadow), pass).unwrap().name, "shadow");
        assert!(plan.resource_at(read(unused), pass).is_none());
    }
    assert!(plan.resource_at(read(shadow), 2).is_none());
    assert!(plan.resource_at(present, 0).is_none());
    assert!(plan.resource_at(present, 1).is_some());
    assert!(plan.resource_at(present, 2).is_some());
}

#[test]
fn ties_follow_declaration_order_and_both_roots_survive() {
    for _ in 0..8 {
        let mut graph = Graph::new().unwrap();
        let a = color(&mut graph, "a", Origin::Output, TextureUse::COPY_SRC);
        let b = color(&mut graph, "b", Origin::Output, TextureUse::COPY_SRC);
        add(
            &mut graph,
            "a",
            &[],
            &[write(a, TextureUse::COLOR, Store::Keep)],
        );
        add(
            &mut graph,
            "b",
            &[],
            &[write(b, TextureUse::COLOR, Store::Keep)],
        );
        graph.export(Access::Texture(b, TextureUse::COPY_SRC));
        graph.export(Access::Texture(a, TextureUse::COPY_SRC));
        let mut order = Vec::new();
        graph
            .compile(SIZE)
            .unwrap()
            .visit(|_, pass| {
                order.push(pass.name);
                Ok::<_, ()>(())
            })
            .unwrap();
        assert_eq!(order, ["a", "b"]);
    }
}

#[test]
fn orders_buffer_upload_before_use_and_rejects_uninitialized_exports() {
    let mut graph = Graph::new().unwrap();
    let buffer = graph.buffer(
        "copy output",
        Origin::Output,
        BufferDesc {
            bytes: 4,
            usage: BufferUse::COPY_SRC.also(BufferUse::COPY_DST),
        },
    );
    let out = Access::Buffer(buffer, BufferUse::COPY_SRC);
    graph.export(out);
    assert_eq!(
        graph.schedule(SIZE).err(),
        Some(GraphError::Uninitialized("copy output"))
    );
    let output = color(&mut graph, "window", Origin::Output, TextureUse::PRESENT);
    add(
        &mut graph,
        "main",
        &[out],
        &[write(output, TextureUse::COLOR, Store::Keep)],
    );
    add(
        &mut graph,
        "copy",
        &[],
        &[Write {
            access: Access::Buffer(buffer, BufferUse::COPY_DST),
            load: false,
            store: Store::Keep,
        }],
    );
    graph.export(Access::Texture(output, TextureUse::PRESENT));
    let plan = graph.compile(SIZE).unwrap();
    plan.visit(|index, pass| {
        assert_eq!(pass.name, ["copy", "main"][index]);
        assert_eq!(plan.resource_at(out, index).unwrap().name, "copy output");
        Ok::<_, ()>(())
    })
    .unwrap();
}

#[test]
fn rejects_two_depth_attachments_even_when_their_descriptors_match() {
    let mut graph = Graph::new().unwrap();
    let a = depth(&mut graph, "a", Extent::Drawable);
    let b = depth(&mut graph, "b", Extent::Drawable);
    add(
        &mut graph,
        "double depth",
        &[],
        &[
            write(a, TextureUse::DEPTH, Store::Keep),
            write(b, TextureUse::DEPTH, Store::Keep),
        ],
    );
    assert_eq!(
        graph.compile(SIZE).err(),
        Some(GraphError::InvalidAttachments("double depth"))
    );
}

#[test]
fn rejects_multisampled_color_readback_without_resolve() {
    let mut graph = Graph::new().unwrap();
    let target = graph.texture(
        "multisampled output",
        Origin::Output,
        TextureDesc {
            extent: Extent::Drawable,
            format: Format::Color(ColorFormat::Rgba8Srgb),
            samples: 4,
            usage: TextureUse::COLOR.also(TextureUse::COPY_SRC),
        },
    );
    add(
        &mut graph,
        "main",
        &[],
        &[write(target, TextureUse::COLOR, Store::Keep)],
    );
    graph.export(Access::Texture(target, TextureUse::COPY_SRC));
    assert_eq!(
        graph.compile(SIZE).err(),
        Some(GraphError::InvalidExport("multisampled output"))
    );
}

#[test]
fn resolve_requires_matching_color_and_a_single_sampled_destination() {
    let good = TextureDesc {
        extent: Extent::Drawable,
        format: Format::Color(ColorFormat::Rgba8Srgb),
        samples: 1,
        usage: TextureUse::RESOLVE.also(TextureUse::COPY_SRC),
    };
    let compile = |source_samples, destination| {
        let mut graph = Graph::new().unwrap();
        let source = graph.texture(
            "multisampled color",
            Origin::Transient,
            TextureDesc {
                samples: source_samples,
                usage: TextureUse::COLOR,
                ..good
            },
        );
        let output = graph.texture("resolved output", Origin::Output, destination);
        add(
            &mut graph,
            "resolve",
            &[],
            &[
                write(source, TextureUse::COLOR, Store::Discard),
                write(output, TextureUse::RESOLVE, Store::Keep),
            ],
        );
        graph.export(Access::Texture(output, TextureUse::COPY_SRC));
        graph.compile(SIZE)
    };
    assert!(compile(4, good).is_ok());
    assert!(matches!(
        compile(1, good),
        Err(GraphError::InvalidAttachments("resolve"))
    ));
    for invalid in [
        TextureDesc { samples: 4, ..good },
        TextureDesc {
            extent: Extent::Fixed([1, 1]),
            ..good
        },
        TextureDesc {
            format: Format::Color(ColorFormat::Bgra8Srgb),
            ..good
        },
    ] {
        assert!(matches!(
            compile(4, invalid),
            Err(GraphError::InvalidAttachments("resolve"))
        ));
    }
}

#[test]
fn rejects_foreign_texture_export_with_a_matching_slot() {
    let mut other = Graph::new().unwrap();
    let foreign = color(&mut other, "foreign", Origin::Output, TextureUse::PRESENT);
    let mut graph = Graph::new().unwrap();
    let local = color(&mut graph, "local", Origin::Output, TextureUse::PRESENT);
    add(
        &mut graph,
        "draw",
        &[],
        &[write(local, TextureUse::COLOR, Store::Keep)],
    );
    graph.export(Access::Texture(foreign, TextureUse::PRESENT));
    assert_eq!(
        graph.compile(SIZE).err(),
        Some(GraphError::InvalidResource(0))
    );
}

#[test]
fn rejects_foreign_buffer_export_and_plan_lookup_with_a_matching_slot() {
    let mut other = Graph::new().unwrap();
    let mut graph = Graph::new().unwrap();
    let buffer = |graph: &mut Graph| {
        graph.buffer(
            "copy target",
            Origin::Output,
            BufferDesc {
                bytes: 16,
                usage: BufferUse::COPY_DST.also(BufferUse::COPY_SRC),
            },
        )
    };
    let foreign = Access::Buffer(buffer(&mut other), BufferUse::COPY_SRC);
    let local = buffer(&mut graph);
    add(
        &mut graph,
        "copy",
        &[],
        &[Write {
            access: Access::Buffer(local, BufferUse::COPY_DST),
            load: false,
            store: Store::Keep,
        }],
    );
    graph.export(Access::Buffer(local, BufferUse::COPY_SRC));
    let plan = graph.compile(SIZE).unwrap();
    assert!(plan.resource_at(foreign, 0).is_none());
    graph.export(foreign);
    assert_eq!(
        graph.compile(SIZE).err(),
        Some(GraphError::InvalidResource(0))
    );
}
