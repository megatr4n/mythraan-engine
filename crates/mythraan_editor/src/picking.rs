use mythraan_ecs::{Entity, World};
use mythraan_math::{
    aabb::Aabb,
    glam::{Mat4, Vec2, Vec3, Vec4},
    ray::Ray,
    transform::{GlobalTransform, Transform},
};
use mythraan_runtime::{StudioCapsuleSize, StudioSphere, StudioView, studio_imported_bounds};

const CUBE: Aabb = Aabb {
    min: Vec3::splat(-0.5),
    max: Vec3::splat(0.5),
};

pub(super) fn bounds(world: &World, entity: Entity) -> Aabb {
    if let Some(size) = StudioCapsuleSize::for_entity(world, entity) {
        let extent = size.half_extents();
        return Aabb {
            min: -extent,
            max: extent,
        };
    }
    studio_imported_bounds(world, entity).unwrap_or(CUBE)
}

/// Resolves a click against the studio's named props.
pub(super) fn pick(
    view: StudioView,
    pixel: Vec2,
    world: &World,
    objects: &[(Entity, String)],
) -> Option<Entity> {
    let origin = Vec2::from_array(view.viewport.origin.map(|value| value as f32));
    let size = Vec2::from_array(view.viewport.size.map(|value| value as f32));
    let local = pixel - origin;
    if !local.cmpge(Vec2::ZERO).all() || !local.cmplt(size).all() {
        return None;
    }
    // The viewport shader draws an opaque axis badge in its lower-left corner.
    let badge = Vec2::new(local.x, size.y - local.y) - Vec2::splat(40.0);
    if badge.length_squared() < 22.5_f32.powi(2) {
        return None;
    }
    let ndc = (local / size * 2.0 - Vec2::ONE) * Vec2::new(1.0, -1.0);
    let direction = view.camera.orientation()
        * Vec3::new(
            ndc.x / view.projection.x_axis.x,
            ndc.y / view.projection.y_axis.y,
            -1.0,
        );
    let eye = view.camera.position();
    let near = view.projection.w_axis.z;
    let ray = Ray {
        origin: eye + direction * near,
        direction,
    };
    let ground = -eye.y / direction.y.min(-1e-5);
    let visible_until = if eye.y > 0.0 && direction.y < 0.0 && ground >= near {
        ground - near
    } else {
        f32::INFINITY
    };

    objects
        .iter()
        .filter_map(|&(entity, _)| {
            world.get::<Transform>(entity)?;
            let model = *world.get::<GlobalTransform>(entity)?;
            let distance = if world.get::<StudioSphere>(entity).is_some() {
                sphere_hit(local_ray(ray, model)?)
            } else {
                prop_hit(ray, model, bounds(world, entity))
            }?;
            (distance < visible_until).then_some((distance, entity))
        })
        .min_by(|(a, first), (b, second)| {
            a.total_cmp(b)
                .then_with(|| first.index().cmp(&second.index()))
                .then_with(|| first.generation().cmp(&second.generation()))
        })
        .map(|(_, entity)| entity)
}

fn local_ray(ray: Ray, model: GlobalTransform) -> Option<Ray> {
    let inverse = model.inverse()?.0;
    Some(Ray {
        origin: inverse.transform_point3(ray.origin),
        direction: inverse.transform_vector3(ray.direction),
    })
}

fn sphere_hit(ray: Ray) -> Option<f32> {
    let origin = ray.origin.as_dvec3();
    let direction = ray.direction.as_dvec3();
    let speed_squared = direction.length_squared();
    let closest_time = -origin.dot(direction) / speed_squared;
    let closest = origin + direction * closest_time;
    let half_span = ((f64::from(StudioSphere::RADIUS).powi(2) - closest.length_squared())
        / speed_squared)
        .sqrt();
    let entry = closest_time - half_span;
    let distance = if entry > 0.0 {
        entry
    } else {
        closest_time + half_span
    } as f32;
    (distance.is_finite() && distance >= 0.0).then_some(distance)
}

fn prop_hit(ray: Ray, model: GlobalTransform, bounds: Aabb) -> Option<f32> {
    let local = local_ray(ray, model)?;
    let entry = local.intersects_aabb(&bounds)?;
    if entry > 0.0 {
        return Some(entry);
    }
    // When the near plane cuts the box, the visible surface is the exit face.
    let far_face = Vec3::select(local.direction.cmpge(Vec3::ZERO), bounds.max, bounds.min);
    let exit_times = (far_face - local.origin) / local.direction;
    let exit = Vec3::select(
        local.direction.cmpeq(Vec3::ZERO),
        Vec3::splat(f32::INFINITY),
        exit_times,
    )
    .min_element();
    (exit.is_finite() && exit >= 0.0).then_some(exit)
}

/// Projects the box edges, clipping in homogeneous space before dividing by W.
pub(super) fn outline(
    view: StudioView,
    model: Mat4,
    bounds: Aabb,
) -> impl Iterator<Item = [Vec2; 2]> {
    let transform = view.projection * view.camera.view() * model;
    let corners: [Vec4; 8] = std::array::from_fn(|index| {
        let side = |bit, min, max| if index & bit == 0 { min } else { max };
        transform
            * Vec4::new(
                side(1, bounds.min.x, bounds.max.x),
                side(2, bounds.min.y, bounds.max.y),
                side(4, bounds.min.z, bounds.max.z),
                1.0,
            )
    });
    let size = Vec2::from_array(view.viewport.size.map(|value| value as f32));
    let origin = Vec2::from_array(view.viewport.origin.map(|value| value as f32));
    (0..8).flat_map(move |index| {
        (0..3).filter_map(move |axis| {
            let other = index ^ (1 << axis);
            if index >= other {
                return None;
            }
            let edge = clip([corners[index], corners[other]])?;
            Some(edge.map(|point| {
                let ndc = Vec2::new(point.x, -point.y) / point.w;
                origin + (ndc + Vec2::ONE) * 0.5 * size
            }))
        })
    })
}

pub(super) fn clip(mut edge: [Vec4; 2]) -> Option<[Vec4; 2]> {
    if edge.iter().any(|point| !point.is_finite()) {
        return None;
    }
    for plane in [
        (|p: Vec4| p.w - p.z) as fn(Vec4) -> f32,
        |p| p.w + p.x,
        |p| p.w - p.x,
        |p| p.w + p.y,
        |p| p.w - p.y,
    ] {
        let [a, b] = edge.map(plane);
        match (a < 0.0, b < 0.0) {
            (true, true) => return None,
            (outside_a, outside_b) if outside_a != outside_b => {
                edge[usize::from(outside_b)] = edge[0].lerp(edge[1], a / (a - b));
            }
            _ => {}
        }
    }
    edge.iter().all(|point| point.w > 0.0).then_some(edge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::{
        camera::{Camera, reversed_perspective},
        glam::Quat,
    };
    use mythraan_runtime::PixelRect;

    fn view(position: Vec3, target: Vec3) -> StudioView {
        StudioView {
            camera: Camera::looking_at(position, target, 3.0).unwrap(),
            projection: reversed_perspective(60.0_f32.to_radians(), 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [101, 53],
                size: [400, 200],
            },
        }
    }

    fn prop(world: &mut World, position: Vec3, scale: Vec3) -> Entity {
        let entity = world.spawn().unwrap();
        world
            .insert(
                entity,
                Transform {
                    translation: position,
                    rotation: Quat::from_rotation_y(0.5),
                    scale,
                },
            )
            .unwrap();
        entity
    }

    #[test]
    fn sphere_picking_misses_the_empty_corners_of_its_mesh_bounds() {
        let mut world = World::new();
        let ball = prop(&mut world, Vec3::new(0.0, 1.0, -4.0), Vec3::ONE);
        world.get_mut::<Transform>(ball).unwrap().rotation = Quat::IDENTITY;
        world.propagate_transforms().unwrap();
        let objects = [(ball, "Sphere 1".to_owned())];
        let view = view(Vec3::Y, Vec3::Y + Vec3::NEG_Z);
        let center = Vec2::new(301.0, 153.0);
        let corner = view.projection * view.camera.view() * Vec4::new(0.44, 1.44, -3.5, 1.0);
        let corner = center + Vec2::new(corner.x * 200.0, -corner.y * 100.0) / corner.w;
        assert_eq!(pick(view, corner, &world, &objects), Some(ball));
        world.insert(ball, StudioSphere).unwrap();
        assert_eq!(pick(view, center, &world, &objects), Some(ball));
        assert_eq!(pick(view, corner, &world, &objects), None);
    }

    #[test]
    fn capsule_picking_uses_the_cap_height_and_capsule_width() {
        let mut world = World::new();
        let capsule = prop(&mut world, Vec3::new(0.0, 1.0, -4.0), Vec3::ONE);
        world.get_mut::<Transform>(capsule).unwrap().rotation = Quat::IDENTITY;
        world
            .insert(capsule, mythraan_runtime::StudioCapsule)
            .unwrap();
        world.propagate_transforms().unwrap();
        let objects = [(capsule, "Capsule 1".to_owned())];
        let view = view(Vec3::Y, Vec3::Y + Vec3::NEG_Z);
        let pixel = |point: Vec3| {
            let clip = view.projection * view.camera.view() * point.extend(1.0);
            Vec2::new(301.0, 153.0) + Vec2::new(clip.x * 200.0, -clip.y * 100.0) / clip.w
        };
        assert_eq!(
            pick(view, pixel(Vec3::new(0.0, 1.65, -3.7)), &world, &objects),
            Some(capsule)
        );
        assert_eq!(
            pick(view, pixel(Vec3::new(0.43, 1.0, -3.7)), &world, &objects),
            None
        );
        let narrow = mythraan_runtime::StudioCapsuleSize::new(0.25, 1.20).unwrap();
        world.insert(capsule, narrow).unwrap();
        assert_eq!(
            pick(view, pixel(Vec3::new(0.0, 1.65, -3.7)), &world, &objects),
            None
        );
        let wide = mythraan_runtime::StudioCapsuleSize::new(0.45, 1.60).unwrap();
        world.insert(capsule, wide).unwrap();
        assert_eq!(
            pick(view, pixel(Vec3::new(0.43, 1.0, -3.7)), &world, &objects),
            Some(capsule)
        );
    }

    #[test]
    fn nearest_rotated_prop_wins_in_the_offset_viewport() {
        let view = view(Vec3::ZERO, Vec3::NEG_Z);
        let mut world = World::new();
        let far = prop(&mut world, Vec3::NEG_Z * 8.0, Vec3::splat(6.0));
        let near = prop(&mut world, Vec3::NEG_Z * 2.0, Vec3::new(0.2, 0.7, 0.4));
        world.propagate_transforms().unwrap();
        let objects = [(far, String::new()), (near, String::new())];
        assert_eq!(
            pick(view, Vec2::new(301.0, 153.0), &world, &objects),
            Some(near)
        );
        assert_eq!(pick(view, Vec2::new(501.0, 153.0), &world, &objects), None);
        assert_eq!(pick(view, Vec2::new(101.0, 153.0), &world, &objects), None);
    }

    #[test]
    fn picking_checks_the_visible_exit_face_at_the_near_plane() {
        let view = view(Vec3::ZERO, Vec3::NEG_Z);
        let mut world = World::new();
        let cut = prop(&mut world, Vec3::NEG_Z * 0.25, Vec3::ONE);
        let in_front = prop(&mut world, Vec3::NEG_Z * 0.25, Vec3::splat(0.1));
        let clipped = prop(&mut world, Vec3::NEG_Z * 0.025, Vec3::splat(0.01));
        world.propagate_transforms().unwrap();
        let pixel = Vec2::new(301.0, 153.0);
        let objects = [
            (clipped, String::new()),
            (cut, String::new()),
            (in_front, String::new()),
        ];
        assert_eq!(pick(view, pixel, &world, &objects), Some(in_front));
        assert_eq!(pick(view, pixel, &world, &objects[..2]), Some(cut));
        assert_eq!(pick(view, pixel, &world, &objects[..1]), None);
    }

    #[test]
    fn picking_skips_occluded_singular_and_stale_props() {
        let view = view(Vec3::Y, Vec3::new(0.0, -2.0, -4.0));
        let mut world = World::new();
        let hidden = prop(&mut world, Vec3::new(0.0, -2.0, -4.0), Vec3::ONE);
        let singular = prop(&mut world, Vec3::new(0.0, 0.5, -0.66), Vec3::ZERO);
        let stale = prop(&mut world, Vec3::new(0.0, 0.5, -0.66), Vec3::ONE);
        assert!(world.despawn(stale));
        let fresh = prop(&mut world, Vec3::new(0.0, 0.5, -0.66), Vec3::ONE);
        assert_eq!(stale.index(), fresh.index());
        world.propagate_transforms().unwrap();
        let objects = [
            (hidden, String::new()),
            (singular, String::new()),
            (stale, String::new()),
        ];
        let pixel = Vec2::new(301.0, 153.0);
        assert_eq!(pick(view, pixel, &world, &objects), None);
        assert_eq!(
            pick(view, pixel, &world, &[(fresh, String::new())]),
            Some(fresh)
        );
    }

    #[test]
    fn box_edges_are_clipped_before_projection() {
        let view = view(Vec3::ZERO, Vec3::NEG_Z);
        assert_eq!(
            outline(view, Mat4::from_translation(Vec3::NEG_Z * 3.0), CUBE).count(),
            12
        );
        assert_eq!(
            outline(view, Mat4::from_translation(Vec3::Z), CUBE).count(),
            0
        );
        let cut: Vec<_> = outline(
            view,
            Mat4::from_translation(Vec3::new(0.35, 0.0, -0.4)),
            CUBE,
        )
        .collect();
        assert!(!cut.is_empty());
        for point in cut.into_iter().flatten() {
            assert!((100.999..=501.001).contains(&point.x), "{point:?}");
            assert!((52.999..=253.001).contains(&point.y), "{point:?}");
        }
    }

    #[test]
    fn tilted_cuboid_outline_matches_twelve_distinct_projected_edges() {
        let view = view(Vec3::ZERO, Vec3::NEG_Z);
        let shape = Aabb {
            min: Vec3::new(-0.2, -0.5, -0.6),
            max: Vec3::new(0.2, 0.5, 0.6),
        };
        let rotation = Quat::from_rotation_z(0.28) * Quat::from_rotation_x(0.37);
        let center = Vec3::new(0.4, 0.1, -4.0);
        let model = Mat4::from_rotation_translation(rotation, center);
        let lines: Vec<_> = outline(view, model, shape).collect();
        assert_eq!(lines.len(), 12);
        for (index, line) in lines.iter().enumerate() {
            assert_ne!(line[0], line[1]);
            assert!(
                !lines[..index]
                    .iter()
                    .any(|earlier| { *earlier == *line || *earlier == [line[1], line[0]] })
            );
        }
        let local = [shape.min, Vec3::new(shape.max.x, shape.min.y, shape.min.z)];
        let expected = local.map(|corner| {
            let world = center + rotation * corner;
            let clip = view.projection * world.extend(1.0);
            let x = 101.0 + (clip.x / clip.w + 1.0) * 200.0;
            let y = 53.0 + (1.0 - clip.y / clip.w) * 100.0;
            Vec2::new(x, y)
        });
        assert!(lines.iter().any(|line| {
            line[0].abs_diff_eq(expected[0], 0.001) && line[1].abs_diff_eq(expected[1], 0.001)
        }));
    }

    #[test]
    fn non_cube_bounds_can_be_picked_outside_the_builtin_cube() {
        let ray = Ray {
            origin: Vec3::new(2.0, 0.5, 3.0),
            direction: Vec3::NEG_Z,
        };
        let wide_model = Aabb {
            min: Vec3::new(-2.5, 0.0, -0.5),
            max: Vec3::new(2.5, 1.0, 0.5),
        };
        assert_eq!(prop_hit(ray, GlobalTransform(Mat4::IDENTITY), CUBE), None);
        assert_eq!(
            prop_hit(ray, GlobalTransform(Mat4::IDENTITY), wide_model),
            Some(2.5)
        );
    }
}
