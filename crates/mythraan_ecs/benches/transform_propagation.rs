//! Measures warmed transform propagation independently of local edits.

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{BenchmarkId, Criterion, SamplingMode};
use mythraan_ecs::prelude::{Changed, Entity, World};
use mythraan_math::glam::{Quat, Vec3};
use mythraan_math::transform::{GlobalTransform, Transform};

const ENTITIES: usize = 10_000;
const FANOUT: usize = 10;
const TREE_SIZE: usize = 1 + FANOUT + FANOUT * FANOUT + FANOUT * FANOUT * FANOUT;
const FIRST_LEAF: usize = 1 + FANOUT + FANOUT * FANOUT;

#[derive(Clone, Copy)]
enum Edit {
    Clean,
    Scan,
    Mark,
    Translate,
}

fn fixture(hierarchy: bool) -> (World, Vec<Entity>, Vec<Entity>) {
    let mut world = World::new();
    let mut entities = Vec::with_capacity(ENTITIES);
    let mut leaves = Vec::with_capacity(ENTITIES);
    for index in 0..ENTITIES {
        let entity = world.spawn().unwrap();
        let local = index % TREE_SIZE;
        let start = index - local;
        world.insert(entity, transform(index)).unwrap();
        if hierarchy && local > 0 {
            world
                .set_parent(entity, Some(entities[start + (local - 1) / FANOUT]))
                .unwrap();
        }
        if !hierarchy || local >= FIRST_LEAF {
            leaves.push(entity);
        }
        entities.push(entity);
    }
    world.propagate_transforms().unwrap();
    world.advance_change_tick().unwrap();
    prepare(&mut world, Edit::Scan, &[]);
    world.propagate_transforms().unwrap();
    (world, entities, leaves)
}

fn transform(index: usize) -> Transform {
    Transform {
        translation: Vec3::new((index % 31) as f32, (index % 13) as f32, 1.0),
        rotation: Quat::from_rotation_y((index % 17) as f32 * 0.025),
        scale: Vec3::new(0.95, 1.05, 1.0),
    }
}

fn prepare(world: &mut World, edit: Edit, targets: &[Entity]) {
    world.advance_change_tick().unwrap();
    match edit {
        Edit::Clean => {}
        Edit::Scan => {
            // Declaring write access invalidates propagation. Leaving the
            // query unvisited keeps all local row ticks unchanged.
            let _access = world.query_mut::<&mut Transform>().unwrap();
        }
        Edit::Mark => {
            for &entity in targets {
                black_box(world.get_mut::<Transform>(entity).unwrap());
            }
        }
        Edit::Translate => {
            for &entity in targets {
                let local = world.get_mut::<Transform>(entity).unwrap();
                local.translation.x = if local.translation.x == 64.0 {
                    65.0
                } else {
                    64.0
                };
            }
        }
    }
}

fn check_fixture(world: &mut World, edit: Edit, targets: &[Entity], expected_writes: usize) {
    prepare(world, edit, targets);
    let mut marked = 0;
    world
        .query_filtered_mut::<&Transform, Changed<Transform>>()
        .unwrap()
        .for_each(|_, _| marked += 1);
    assert_eq!(marked, targets.len());
    world.propagate_transforms().unwrap();
    let mut written = 0;
    world
        .query_filtered_mut::<&GlobalTransform, Changed<GlobalTransform>>()
        .unwrap()
        .for_each(|_, _| written += 1);
    assert_eq!(written, expected_writes);
}

fn propagate(c: &mut Criterion) {
    let mut group = c.benchmark_group("transform_propagation");
    group.sampling_mode(SamplingMode::Flat);
    for (topology, hierarchy) in [("flat", false), ("forest", true)] {
        let mut cases = vec![("clean", Edit::Clean, 0), ("scan", Edit::Scan, 0)];
        for (label, count) in [("mark_1", 100), ("mark_10", 1_000), ("mark_100", ENTITIES)] {
            cases.push((label, Edit::Mark, count));
        }
        for (label, count) in [
            ("translate_1", 100),
            ("translate_10", 1_000),
            ("translate_100", ENTITIES),
        ] {
            cases.push((label, Edit::Translate, count));
        }
        if hierarchy {
            cases.push(("translate_root", Edit::Translate, 1));
        }
        for (label, edit, count) in cases {
            group.bench_function(BenchmarkId::new(topology, label), |b| {
                let (mut world, entities, leaves) = fixture(hierarchy);
                let (targets, writes) = if label == "translate_root" {
                    (&entities[..1], TREE_SIZE)
                } else {
                    let targets = if count == ENTITIES {
                        &entities
                    } else {
                        &leaves
                    };
                    let writes = if matches!(edit, Edit::Translate) {
                        count
                    } else {
                        0
                    };
                    (&targets[..count], writes)
                };
                check_fixture(&mut world, edit, targets, writes);
                if matches!(edit, Edit::Clean) {
                    b.iter(|| black_box(&mut world).propagate_transforms().unwrap());
                } else {
                    b.iter_custom(|iterations| {
                        let mut measured = Duration::ZERO;
                        for _ in 0..iterations {
                            prepare(&mut world, edit, targets);
                            let start = Instant::now();
                            black_box(&mut world).propagate_transforms().unwrap();
                            measured += start.elapsed();
                        }
                        measured
                    });
                }
            });
        }
    }
    group.finish();
}

fn matrix_kernel(c: &mut Criterion) {
    let mut group = c.benchmark_group("transform_kernel");
    group.sampling_mode(SamplingMode::Flat);
    let rows: Vec<_> = (0..ENTITIES)
        .map(|index| {
            let parent: GlobalTransform = transform(index / FANOUT).into();
            let local = transform(index);
            let global = parent.compose(local.into());
            (parent, local, global, Some(global))
        })
        .collect();
    group.bench_function("compose", |b| {
        b.iter(|| {
            for &(parent, local, _, _) in black_box(&rows) {
                black_box(parent.compose(local.into()));
            }
        });
    });
    group.bench_function("compare_cached", |b| {
        b.iter(|| {
            for &(_, _, global, cached) in black_box(&rows) {
                black_box(cached == Some(global));
            }
        });
    });
    group.finish();
}

fn main() {
    // The stamp is emitted outside the timed region. It distinguishes two
    // independent builds of the same ECS source in the A/B baseline.
    eprintln!(
        "build={}",
        option_env!("MYTHRAAN_PROPAGATION_BUILD").unwrap_or("local")
    );
    let mut criterion = Criterion::default()
        .confidence_level(0.95)
        .sample_size(40)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .configure_from_args();
    propagate(&mut criterion);
    matrix_kernel(&mut criterion);
    criterion.final_summary();
}
