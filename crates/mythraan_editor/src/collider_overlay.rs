use egui::{Color32, Rect, Shape, Stroke, epaint::ClippedShape, pos2};
use mythraan_math::{
    aabb::Aabb,
    glam::{Mat4, Quat, Vec2, Vec3},
    transform::Transform,
};
use mythraan_runtime::{
    StudioCapsuleSize, StudioCollider, StudioColliderRole, StudioSphere, StudioView,
};

use crate::picking::{clip, outline};

fn color(role: StudioColliderRole) -> Color32 {
    match role {
        StudioColliderRole::Dynamic => Color32::from_rgb(91, 225, 168),
        StudioColliderRole::Static => Color32::from_rgb(112, 176, 255),
        StudioColliderRole::Lift => Color32::from_rgb(253, 185, 83),
    }
}

pub(super) fn shapes(
    view: StudioView,
    colliders: &[StudioCollider],
    scale: f32,
) -> Vec<ClippedShape> {
    let to_points = |point: Vec2| pos2(point.x / scale, point.y / scale);
    let origin = Vec2::from_array(view.viewport.origin.map(|v| v as f32));
    let size = Vec2::from_array(view.viewport.size.map(|v| v as f32));
    let clip_rect = Rect::from_min_max(to_points(origin), to_points(origin + size));
    colliders
        .iter()
        .flat_map(|collider| {
            let shape = collider.shape;
            let model = Mat4::from_rotation_translation(shape.rotation, shape.center);
            let bounds = Aabb {
                min: -shape.half_extents,
                max: shape.half_extents,
            };
            // Keep the role color visible beside the thinner selection outline.
            let stroke = Stroke::new(2.5, color(collider.role));
            outline(view, model, bounds).map(move |line| {
                ClippedShape::new(clip_rect, Shape::line_segment(line.map(to_points), stroke))
            })
        })
        .collect()
}

pub(super) fn sphere_shapes(
    view: StudioView,
    pose: Transform,
    scale: f32,
) -> impl Iterator<Item = ClippedShape> {
    const SEGMENTS: u16 = 32;
    let to_points = move |point: Vec2| pos2(point.x / scale, point.y / scale);
    let origin = Vec2::from_array(view.viewport.origin.map(|v| v as f32));
    let size = Vec2::from_array(view.viewport.size.map(|v| v as f32));
    let clip_rect = Rect::from_min_max(to_points(origin), to_points(origin + size));
    let project = view.projection * view.camera.view();
    let rim = view.camera.orientation();
    let guide = pose.rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    [rim, guide].into_iter().flat_map(move |rotation| {
        let world_to_clip = project * Mat4::from_rotation_translation(rotation, pose.translation);
        let point = move |index| {
            let theta = f32::from(index) * std::f32::consts::TAU / f32::from(SEGMENTS);
            let (y, x) = theta.sin_cos();
            world_to_clip * (StudioSphere::RADIUS * Vec3::new(x, y, 0.0)).extend(1.0)
        };
        (0..SEGMENTS).filter_map(move |index| {
            let edge = clip([point(index), point(index + 1)])?;
            let points = edge
                .map(|p| to_points(origin + (Vec2::new(p.x, -p.y) / p.w + Vec2::ONE) * 0.5 * size));
            Some(ClippedShape::new(
                clip_rect,
                Shape::line_segment(points, Stroke::new(2.0, color(StudioColliderRole::Dynamic))),
            ))
        })
    })
}

pub(super) fn capsule_shapes(
    view: StudioView,
    pose: Transform,
    dimensions: StudioCapsuleSize,
    scale: f32,
) -> impl Iterator<Item = ClippedShape> {
    const STEPS: u16 = 16;
    const VERTICES: u16 = 2 * (STEPS + 1);
    let origin = Vec2::from_array(view.viewport.origin.map(|v| v as f32));
    let size = Vec2::from_array(view.viewport.size.map(|v| v as f32));
    let to_points = move |point: Vec2| pos2(point.x / scale, point.y / scale);
    let clip_rect = Rect::from_min_max(to_points(origin), to_points(origin + size));
    let model = Mat4::from_rotation_translation(pose.rotation, pose.translation);
    let project = view.projection * view.camera.view() * model;
    [Vec3::X, Vec3::Z].into_iter().flat_map(move |side| {
        let point = move |index: u16| {
            let bottom = index > STEPS;
            let step = if bottom { index - 1 } else { index };
            let theta = f32::from(step) * std::f32::consts::PI / f32::from(STEPS);
            let (y, x) = theta.sin_cos();
            let center = if bottom {
                -dimensions.half_segment()
            } else {
                dimensions.half_segment()
            };
            let local = Vec3::Y * center + dimensions.radius() * (side * x + Vec3::Y * y);
            project * local.extend(1.0)
        };
        (0..VERTICES).filter_map(move |index| {
            let edge = clip([point(index), point((index + 1) % VERTICES)])?;
            let points = edge
                .map(|p| to_points(origin + (Vec2::new(p.x, -p.y) / p.w + Vec2::ONE) * 0.5 * size));
            Some(ClippedShape::new(
                clip_rect,
                Shape::line_segment(points, Stroke::new(2.0, color(StudioColliderRole::Dynamic))),
            ))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythraan_math::{
        camera::{Camera, reversed_perspective},
        glam::{Quat, Vec3},
        transform::Transform,
    };
    use mythraan_runtime::{
        PixelRect, STUDIO_CUBE_MESH_ID, STUDIO_NEUTRAL_MATERIAL_ID, studio_outliner,
        studio_world_from_document,
    };
    use mythraan_scene::{SceneDocument, SceneObject};

    #[test]
    fn capsule_overlay_projects_the_straight_side_and_clips_behind_the_camera() {
        let view = StudioView {
            camera: Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 3.0).unwrap(),
            projection: reversed_perspective(1.0, 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [90, 30],
                size: [400, 200],
            },
        };
        let pose = Transform {
            translation: Vec3::new(0.2, 0.1, -4.0),
            rotation: Quat::from_rotation_z(0.9),
            ..Transform::IDENTITY
        };
        for (radius, height) in [(0.25, 1.2), (0.45, 1.6)] {
            let dimensions = StudioCapsuleSize::new(radius, height).unwrap();
            assert_capsule_outline(view, pose, dimensions);
        }
    }

    fn assert_capsule_outline(view: StudioView, pose: Transform, dimensions: StudioCapsuleSize) {
        let lines: Vec<_> = capsule_shapes(view, pose, dimensions, 2.0).collect();
        assert_eq!(lines.len(), 68);
        let egui::Shape::LineSegment { points, .. } = lines[16].shape else {
            panic!("expected the capsule side");
        };
        for (point, sign) in points.into_iter().zip([1.0, -1.0]) {
            let corner = Vec3::new(-dimensions.radius(), sign * dimensions.half_segment(), 0.0);
            let world = pose.translation + pose.rotation * corner;
            let projected = view.projection * view.camera.view() * world.extend(1.0);
            let pixel = Vec2::new(90.0, 30.0)
                + Vec2::new(400.0, 200.0)
                    * 0.5
                    * (Vec2::new(projected.x, -projected.y) / projected.w + Vec2::ONE);
            assert!((Vec2::new(point.x, point.y) * 2.0 - pixel).length() < 0.01);
        }
        assert_eq!(
            lines[16].clip_rect,
            Rect::from_min_max(pos2(45.0, 15.0), pos2(245.0, 115.0))
        );
        assert_eq!(
            capsule_shapes(
                view,
                Transform {
                    translation: Vec3::Z * 2.0,
                    ..pose
                },
                dimensions,
                2.0
            )
            .count(),
            0
        );
    }

    #[test]
    fn ball_guide_uses_the_solved_pose_and_viewport_clip() {
        let view = StudioView {
            camera: Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 3.0).unwrap(),
            projection: reversed_perspective(1.0, 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [90, 30],
                size: [400, 200],
            },
        };
        let start = Transform {
            translation: Vec3::NEG_Z * 4.0,
            ..Transform::IDENTITY
        };
        let rolled = Transform {
            rotation: Quat::from_rotation_z(0.9),
            ..start
        };
        let first: Vec<_> = sphere_shapes(view, start, 2.0).collect();
        let second: Vec<_> = sphere_shapes(view, rolled, 2.0).collect();
        assert_eq!(first.len(), 64);
        assert_eq!(first[0].shape, second[0].shape);
        assert_ne!(first[32].shape, second[32].shape);
        assert_eq!(
            second[0].clip_rect,
            Rect::from_min_max(pos2(45.0, 15.0), pos2(245.0, 115.0))
        );
    }

    #[test]
    fn collider_lines_use_current_view_and_fractional_pixel_scale() {
        let authored = Transform {
            translation: Vec3::new(0.45, 1.2, -4.0),
            rotation: Quat::from_rotation_z(0.28),
            scale: Vec3::new(0.4, 1.0, 1.2),
        };
        let scene = SceneDocument::new(
            2,
            vec![SceneObject {
                id: 1,
                name: "Wall".into(),
                transform: authored.into(),
                mesh: STUDIO_CUBE_MESH_ID,
                material: STUDIO_NEUTRAL_MATERIAL_ID,
            }],
        )
        .unwrap();
        let (world, _) = studio_world_from_document(&scene).unwrap();
        let collider = StudioCollider::authored(
            &world,
            studio_outliner(&world)[0].0,
            StudioColliderRole::Dynamic,
        )
        .unwrap();
        let target = Vec3::new(0.0, 1.0, -4.0);
        let view = StudioView {
            camera: Camera::looking_at(Vec3::ZERO, target, 3.0).unwrap(),
            projection: reversed_perspective(60.0_f32.to_radians(), 2.0, 0.1).unwrap(),
            viewport: PixelRect {
                origin: [101, 53],
                size: [400, 200],
            },
        };
        let next = StudioView {
            camera: Camera::looking_at(Vec3::new(0.35, 0.15, 0.0), target, 3.0).unwrap(),
            viewport: PixelRect {
                origin: [129, 77],
                size: [500, 250],
            },
            ..view
        };
        let scale = 1.25;
        let first = shapes(view, &[collider], scale);
        let second = shapes(next, &[collider], scale);
        assert_eq!(first.len(), 12);
        assert_eq!(second.len(), 12);
        let egui::Shape::LineSegment { points, stroke } = second[0].shape else {
            panic!("expected a collider line");
        };
        let local_corner = -authored.scale * 0.5;
        let corner = authored.translation + authored.rotation * local_corner;
        let projected = next.projection * next.camera.view() * corner.extend(1.0);
        let expected = Vec2::new(129.0, 77.0)
            + Vec2::new(500.0, 250.0)
                * 0.5
                * (Vec2::new(projected.x, -projected.y) / projected.w + Vec2::ONE);
        assert!((Vec2::new(points[0].x, points[0].y) * scale - expected).length() < 0.01);
        assert_eq!(stroke.color, color(StudioColliderRole::Dynamic));
        assert_eq!(
            second[0].clip_rect.min,
            egui::pos2(129.0 / scale, 77.0 / scale)
        );
        assert!(first[0].clip_rect != second[0].clip_rect);
        assert_ne!(
            color(StudioColliderRole::Static),
            color(StudioColliderRole::Dynamic)
        );
        assert_ne!(
            color(StudioColliderRole::Lift),
            color(StudioColliderRole::Static)
        );
        assert_ne!(
            color(StudioColliderRole::Lift),
            color(StudioColliderRole::Dynamic)
        );
    }
}
