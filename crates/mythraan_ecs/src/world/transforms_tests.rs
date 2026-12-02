use mythraan_math::{glam::Vec3, rng::Rng};

use crate::CommandBuffer;

use super::*;

#[test]
fn propagation_restores_cache_after_a_despawn_destructor_unwinds() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    struct PanicOnDrop;

    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("intentional destructor failure");
        }
    }

    let mut world = World::new();
    let entity = world.spawn().unwrap();
    let local = Transform {
        translation: Vec3::X,
        ..Transform::IDENTITY
    };
    world.insert(entity, local).unwrap();
    world.propagate_transforms().unwrap();
    world.advance_change_tick().unwrap();

    world.insert(entity, PanicOnDrop).unwrap();

    // The small-world cleanup visits erased storages by key. Arrange the
    // removal order explicitly because TypeId ordering varies by build.
    let types = [
        TypeId::of::<GlobalTransform>(),
        TypeId::of::<PanicOnDrop>(),
        TypeId::of::<Transform>(),
    ];
    let mut cleanup_order = types;
    cleanup_order.sort_unstable();
    let storages = types.map(|id| world.components.remove(&id).unwrap());
    world
        .components
        .extend(cleanup_order.into_iter().zip(storages));
    let despawn = catch_unwind(AssertUnwindSafe(|| world.despawn(entity)));
    let storages = cleanup_order.map(|id| world.components.remove(&id).unwrap());
    world.components.extend(types.into_iter().zip(storages));

    assert!(despawn.is_err());
    assert!(world.is_alive(entity));
    assert_eq!(world.get::<Transform>(entity), Some(&local));
    assert!(world.get::<GlobalTransform>(entity).is_none());

    world.propagate_transforms().unwrap();
    assert_eq!(
        world.get::<GlobalTransform>(entity),
        Some(&GlobalTransform::from(local)),
        "propagation must restore the interrupted cache"
    );
    assert!(world.despawn(entity));
}

fn snapshot(world: &World) -> Vec<(Entity, GlobalTransform, u64, u64)> {
    let Some(globals) = world.storage::<GlobalTransform>() else {
        return Vec::new();
    };
    let (_, ticks, values) = globals.query_parts_ref();
    let mut rows: Vec<_> = (0..values.len())
        .map(|row| {
            let tick = &ticks[row];
            (
                globals.entities()[row],
                values[row],
                tick.added,
                tick.changed(),
            )
        })
        .collect();
    rows.sort_unstable_by_key(|(entity, ..)| (entity.index(), entity.generation()));
    rows
}

#[test]
fn propagation_keeps_the_remaining_parent_link_after_a_detach() {
    fn scenario(mut propagate: impl FnMut(&mut World)) -> Vec<(Entity, GlobalTransform, u64, u64)> {
        let mut world = World::new();
        let parent = world.spawn().unwrap();
        let child = world.spawn().unwrap();
        let detached = world.spawn().unwrap();
        for (entity, x) in [(parent, 10.0), (child, 1.0), (detached, 2.0)] {
            world
                .insert(
                    entity,
                    Transform {
                        translation: Vec3::X * x,
                        ..Transform::IDENTITY
                    },
                )
                .unwrap();
        }
        propagate(&mut world);
        world.set_parent(child, Some(parent)).unwrap();
        world.set_parent(detached, Some(parent)).unwrap();
        world.set_parent(detached, None).unwrap();
        propagate(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(child).unwrap().0.w_axis.x,
            11.0
        );

        world.get_mut::<Transform>(parent).unwrap().translation.x = 20.0;
        propagate(&mut world);
        assert_eq!(
            world.get::<GlobalTransform>(child).unwrap().0.w_axis.x,
            21.0
        );
        snapshot(&world)
    }

    let full = scenario(|world| world.propagate_transforms_full().unwrap());
    assert_eq!(
        scenario(|world| world.propagate_transforms().unwrap()),
        full
    );
}

#[test]
fn propagation_creates_the_first_cache_after_an_empty_flat_pass() {
    fn scenario(mut propagate: impl FnMut(&mut World)) -> Vec<(Entity, GlobalTransform, u64, u64)> {
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, Transform::IDENTITY).unwrap();
        assert!(world.remove::<Transform>(entity).is_some());
        propagate(&mut world);
        assert!(world.storage::<GlobalTransform>().is_none());
        world.advance_change_tick().unwrap();

        let local = Transform {
            translation: Vec3::Y,
            ..Transform::IDENTITY
        };
        world.insert(entity, local).unwrap();
        propagate(&mut world);
        assert_eq!(world.get::<GlobalTransform>(entity), Some(&local.into()));
        snapshot(&world)
    }

    let full = scenario(|world| world.propagate_transforms_full().unwrap());
    assert_eq!(
        scenario(|world| world.propagate_transforms().unwrap()),
        full
    );
}

#[test]
fn flat_propagation_matches_full_traversal_across_seeded_worlds() {
    let seeds = if cfg!(miri) { 4 } else { 256 };
    for seed in 0..seeds {
        let mut rng = Rng::from_seed(seed);
        let mut worlds = [World::new(), World::new()];
        let mut nodes = [Vec::new(), Vec::new()];
        for n in 0..(5 + rng.next_u32() % 12) {
            for (world, nodes) in worlds.iter_mut().zip(&mut nodes) {
                let entity = world.spawn().unwrap();
                nodes.push(entity);
                world
                    .insert(
                        entity,
                        Transform {
                            translation: Vec3::X * n as f32,
                            ..Transform::IDENTITY
                        },
                    )
                    .unwrap();
            }
        }

        for step in 0..36 {
            let index = 1 + rng.next_u32() as usize % (nodes[0].len() - 1);
            let child_offset = (rng.next_u32() % 91) as f32;
            // Each cycle exercises a first link, a pass under a stable
            // hierarchy, and the return to flat propagation.
            let operation = step % 12;
            for (world, nodes) in worlds.iter_mut().zip(&mut nodes) {
                if step % 5 != 0 {
                    world.advance_change_tick().unwrap();
                }
                let entity = nodes[index];
                match operation {
                    0 | 1 | 4 | 7 => {
                        world.get_mut::<Transform>(entity).unwrap().translation.y = child_offset;
                        if operation == 7 {
                            world.get_mut::<Transform>(nodes[0]).unwrap().translation.z =
                                child_offset;
                        }
                    }
                    2 => {
                        // Exercise dense fill, including a callback with no
                        // write for the remaining rows.
                        world
                            .query_mut::<&mut Transform>()
                            .unwrap()
                            .for_each(|e, local| {
                                if e == entity {
                                    local.translation.z = child_offset;
                                }
                            });
                    }
                    3 => {
                        let _access = world.query_mut::<&mut Transform>().unwrap();
                    }
                    5 => world.set_parent(nodes[1], Some(nodes[0])).unwrap(),
                    6 => {
                        world.get_mut::<Transform>(nodes[0]).unwrap().translation.x = child_offset;
                        if child_offset < 45.0 {
                            world.set_parent(nodes[1], Some(nodes[2])).unwrap();
                        }
                    }
                    8 => world.set_parent(nodes[1], None).unwrap(),
                    9 => {
                        let mut commands = CommandBuffer::new();
                        commands.despawn(entity);
                        let fresh = commands.spawn();
                        commands.insert(&fresh, Transform::IDENTITY);
                        let report = commands.flush(world);
                        assert!(report.failures().is_empty());
                        let fresh = report.resolve(&fresh).unwrap();
                        assert_eq!(fresh.index(), entity.index());
                        assert_ne!(fresh.generation(), entity.generation());
                        nodes[index] = fresh;
                        assert!(world.get::<GlobalTransform>(entity).is_none());
                    }
                    10 => {
                        assert!(world.remove::<GlobalTransform>(entity).is_some());
                        world
                            .get_mut::<GlobalTransform>(nodes[0])
                            .unwrap()
                            .0
                            .w_axis
                            .y += 99.0;
                    }
                    11 => {
                        assert!(world.remove::<Transform>(entity).is_some());
                        world.insert(entity, Transform::IDENTITY).unwrap();
                    }
                    _ => unreachable!(),
                }
            }
            worlds[0].propagate_transforms().unwrap();
            worlds[1].propagate_transforms_full().unwrap();
            assert_eq!(
                snapshot(&worlds[0]),
                snapshot(&worlds[1]),
                "seed {seed}, step {step}"
            );
            let before = snapshot(&worlds[0]);
            worlds[0].propagate_transforms().unwrap();
            assert_eq!(snapshot(&worlds[0]), before);
        }
    }
}
