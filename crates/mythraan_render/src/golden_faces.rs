use mythraan_math::{
    color::Color,
    glam::{
        Mat4, Vec2, Vec3, Vec4,
        camera::rh::{proj::directx::perspective_infinite_reverse, view::look_at_mat4},
    },
    transform::GlobalTransform,
};

use crate::cube_lighting::{BASE, lambert, light_uniforms};

pub(super) struct Face {
    pub(super) label: &'static str,
    center: Vec2,
    interior: [Vec2; 4],
    pub(super) expected: [u8; 4],
}

impl Face {
    pub(super) fn center_pixel(&self) -> [usize; 2] {
        self.center
            .floor()
            .as_uvec2()
            .to_array()
            .map(|v| v as usize)
    }

    fn contains(&self, pixel: Vec2) -> bool {
        let edges = std::array::from_fn::<_, 4, _>(|i| {
            let start = self.interior[i];
            let end = self.interior[(i + 1) % 4];
            (end - start).perp_dot(pixel - start)
        });
        edges.iter().all(|&cross| cross > 0.0) || edges.iter().all(|&cross| cross < 0.0)
    }

    pub(super) fn mean_rgb(&self, pixels: &[[u8; 4]], width: usize) -> ([f64; 3], usize) {
        let mut sum = [0u32; 3];
        let mut count = 0;
        for (i, pixel) in pixels.iter().enumerate() {
            let center = Vec2::new((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
            if self.contains(center) {
                for (total, &channel) in sum.iter_mut().zip(pixel) {
                    *total += u32::from(channel);
                }
                count += 1;
            }
        }
        assert!(count > 0, "no interior pixels in face {}", self.label);
        (sum.map(|sum| f64::from(sum) / count as f64), count)
    }
}

pub(super) fn fixture_faces([width, height]: [u32; 2]) -> [Face; 3] {
    let model = Mat4::from_rotation_y(15.0_f32.to_radians());
    let view = look_at_mat4(Vec3::new(3.0, 2.0, 4.0), Vec3::ZERO, Vec3::Y);
    let projection =
        perspective_infinite_reverse(60.0_f32.to_radians(), width as f32 / height as f32, 0.1);
    let clip = projection * view * model;
    let project = |point| {
        let ndc = clip.project_point3(point);
        Vec2::new(
            (ndc.x * 0.5 + 0.5) * width as f32,
            (0.5 - ndc.y * 0.5) * height as f32,
        )
    };

    let normal_matrix = GlobalTransform(model).normal_matrix().unwrap();
    let [direction, light] = light_uniforms().map(Vec4::from_array);
    let base = Vec4::from_array(BASE).truncate();
    let axes = [
        ("+X", Vec3::X, Vec3::Y, Vec3::Z),
        ("+Y", Vec3::Y, Vec3::Z, Vec3::X),
        ("+Z", Vec3::Z, Vec3::X, Vec3::Y),
    ];
    axes.map(|(label, normal, horizontal, vertical)| {
        let center = normal * 0.5;
        let world_normal = (normal_matrix * normal).normalize();
        let linear = lambert(
            base,
            world_normal,
            direction.truncate(),
            light.truncate(),
            direction.w,
            light.w,
        );
        // Project a slightly inset face to omit rasterization edges from the preview averages.
        let h = horizontal * 0.46;
        let v = vertical * 0.46;
        Face {
            label,
            center: project(center),
            interior: [
                center - h - v,
                center + h - v,
                center + h + v,
                center - h + v,
            ]
            .map(project),
            expected: srgb_bytes(linear.extend(BASE[3]).to_array()),
        }
    })
}

fn srgb_bytes(linear: [f32; 4]) -> [u8; 4] {
    Color::from_linear_rgba(linear.map(|channel| channel.clamp(0.0, 1.0)))
        .to_srgba()
        .map(|channel| (channel * 255.0).round() as u8)
}

#[test]
fn converts_linear_fixture_colors_to_srgb_bytes() {
    assert_eq!(srgb_bytes([0.0, 0.002, 0.5, 1.0]), [0, 7, 188, 255]);
    assert_eq!(srgb_bytes([-1.0, 0.0, 2.0, 0.5]), [0, 0, 255, 128]);
}

#[test]
fn projected_face_centers_are_unique_interiors() {
    let faces = fixture_faces([96, 96]);
    let wide_faces = fixture_faces([160, 96]);
    let centers = [
        Vec2::new(55.40135, 49.10333),
        Vec2::new(48.0, 40.57693),
        Vec2::new(44.87455, 50.89188),
    ];
    for ((face, wide_face), center) in faces.iter().zip(&wide_faces).zip(centers) {
        assert!(face.center.abs_diff_eq(center, 1e-3));
        assert!(wide_face.center.abs_diff_eq(center + Vec2::X * 32.0, 1e-3));
    }
    for face in &faces {
        let [x, y] = face.center_pixel();
        let pixel = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
        assert!((0..96).contains(&x) && (0..96).contains(&y));
        for other in &faces {
            assert_eq!(other.contains(pixel), face.label == other.label);
        }
    }
    assert!(faces[0].expected[0] < faces[2].expected[0]);
    assert!(faces[2].expected[0] < faces[1].expected[0]);
}

#[test]
fn averages_interior_pixels_without_background_or_alpha() {
    let width = 6;
    let face = Face {
        label: "sample",
        center: Vec2::new(2.0, 2.0),
        interior: [
            Vec2::new(1.0, 1.0),
            Vec2::new(3.0, 1.0),
            Vec2::new(3.0, 3.0),
            Vec2::new(1.0, 3.0),
        ],
        expected: [0; 4],
    };
    let mut pixels = [[255; 4]; 36];
    pixels[7..9].copy_from_slice(&[[60, 40, 20, 255], [80, 60, 40, 255]]);
    pixels[13..15].copy_from_slice(&[[80, 60, 40, 128], [100, 80, 60, 0]]);
    assert_eq!(face.mean_rgb(&pixels, width), ([80.0, 60.0, 40.0], 4));
}
