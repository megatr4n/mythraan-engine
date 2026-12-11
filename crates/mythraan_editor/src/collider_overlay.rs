use egui::{Color32, Rect, Shape, Stroke, epaint::ClippedShape, pos2};
use mythraan_math::{
    aabb::Aabb,
    glam::{Mat4, Vec2},
};
use mythraan_runtime::{StudioCollider, StudioColliderRole, StudioView};

use crate::picking::outline;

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
