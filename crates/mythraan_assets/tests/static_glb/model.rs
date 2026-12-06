use mythraan_assets::{GlbError, decode_static_glb, decode_static_model_glb};
use mythraan_math::glam::Vec3;

use crate::support::{FIXTURE, fixture_parts, glb, scene_fixture};

#[test]
fn imports_primitives_in_source_order_and_keeps_the_single_mesh_api_strict() {
    let (json, data) = fixture_parts();
    let json = json.replace(
        "\"indices\":3}",
        "\"indices\":3},{\"attributes\":{\"POSITION\":0,\"NORMAL\":1},\"indices\":3}",
    );
    let bytes = glb(&json, data);
    let mesh = decode_static_glb(FIXTURE).unwrap();
    let model = decode_static_model_glb(&bytes).unwrap();
    let [first, second] = model.parts.as_slice() else {
        panic!("expected exactly two parts");
    };
    assert_eq!(
        (first.node_index, first.mesh_index, first.primitive_index),
        (0, 0, 0)
    );
    assert_eq!(
        (second.node_index, second.mesh_index, second.primitive_index),
        (0, 0, 1)
    );
    assert_eq!(first.geometry, mesh);
    assert_eq!(model.bounds, mesh.bounds);
    assert_eq!(second.geometry.indices, mesh.indices);
    assert!(
        second
            .geometry
            .vertices
            .iter()
            .all(|vertex| vertex.uv == [0.0; 2])
    );
    assert!(matches!(
        decode_static_glb(&bytes),
        Err(GlbError::Unsupported("expected one primitive"))
    ));
}

#[test]
fn validates_the_position_reference_of_every_primitive() {
    let (json, data) = fixture_parts();
    let json = json.replace(
        "\"indices\":3}",
        "\"indices\":3},{\"attributes\":{\"POSITION\":4294967295},\"indices\":3}",
    );
    assert!(matches!(
        decode_static_model_glb(&glb(&json, data)),
        Err(GlbError::Document(message)) if message == "missing or invalid POSITION reference"
    ));
}

#[test]
fn imports_shared_mesh_instances_in_the_listed_root_order() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(
        r#"{"nodes":[1,0]}"#,
        r#"{"mesh":0,"translation":[3,0,0]},{"mesh":0,"translation":[-3,0,0]}"#,
    );
    let bytes = glb(&json, data);
    let model = decode_static_model_glb(&bytes).unwrap();
    assert_eq!(decode_static_model_glb(&bytes).unwrap(), model);
    let [first, second] = model.parts.as_slice() else {
        panic!("expected exactly two mesh instances");
    };
    assert_eq!((first.node_index, first.mesh_index), (1, 0));
    assert_eq!((second.node_index, second.mesh_index), (0, 0));
    assert_eq!(first.geometry.vertices[0].position, [-2.0, 2.0, -3.0]);
    assert_eq!(second.geometry.vertices[0].position, [4.0, 2.0, -3.0]);
    assert_eq!(model.bounds.min, Vec3::new(-2.0, 2.0, -3.0));
    assert_eq!(model.bounds.max, Vec3::new(8.0, 3.0, -1.0));
}

#[test]
fn selects_the_declared_default_or_the_only_scene() {
    let (json, data) = fixture_parts();
    let default_mesh =
        decode_static_model_glb(&glb(&json.replace("\"scene\":0,", ""), data)).unwrap();
    assert_eq!(default_mesh.parts[0].node_index, 0);

    let two_scenes = scene_fixture(r#"{"nodes":[0]},{"nodes":[1]}"#, r#"{"mesh":0},{"mesh":0}"#);
    let selected = decode_static_model_glb(&glb(
        &two_scenes.replace("\"scene\":0", "\"scene\":1"),
        data,
    ))
    .unwrap();
    assert_eq!(selected.parts.len(), 1);
    assert_eq!(selected.parts[0].node_index, 1);
    assert!(matches!(
        decode_static_model_glb(&glb(&two_scenes.replace("\"scene\":0,", ""), data)),
        Err(GlbError::Unsupported(
            "expected a default scene or exactly one scene"
        ))
    ));
}

#[test]
fn walks_children_depth_first_and_applies_parent_transform_before_baking() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(
        r#"{"nodes":[3,0]}"#,
        r#"{"translation":[10,-2,4],"scale":[2,3,4],"children":[2,1]},
           {"mesh":0,"translation":[0,1,0]},
           {"mesh":0,"rotation":[0,0.70710678,0,0.70710678],"translation":[1,0,0],"children":[4]},
           {"mesh":0,"translation":[-4,0,0]},
           {"mesh":0,"translation":[0,0,1]}"#,
    );
    let model = decode_static_model_glb(&glb(&json, data)).unwrap();
    let [root, first_child, grandchild, last_child] = model.parts.as_slice() else {
        panic!("expected four parts in depth-first order");
    };
    assert_eq!(
        [
            root.node_index,
            first_child.node_index,
            grandchild.node_index,
            last_child.node_index
        ],
        [3, 2, 4, 1],
    );
    let first = first_child.geometry.vertices[0];
    assert!(Vec3::from_array(first.position).abs_diff_eq(Vec3::new(6.0, 4.0, 0.0), 1.0e-6));
    assert!(
        Vec3::from_array(first.normal).abs_diff_eq(Vec3::new(-3.0, 4.0, 0.0).normalize(), 1.0e-6)
    );
    assert!(
        Vec3::from_array(grandchild.geometry.vertices[0].position)
            .abs_diff_eq(Vec3::new(8.0, 4.0, 0.0), 1.0e-6)
    );
    assert!(
        model
            .bounds
            .min
            .abs_diff_eq(Vec3::new(-3.0, 2.0, -16.0), 1.0e-6)
    );
    assert!(
        model
            .bounds
            .max
            .abs_diff_eq(Vec3::new(20.0, 10.0, 0.0), 1.0e-6)
    );
}

#[test]
fn keeps_normal_orthogonality_when_valid_local_transforms_compose_to_shear() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(
        r#"{"nodes":[0]}"#,
        r#"{"children":[1],"scale":[2,3,4]},
           {"mesh":0,"rotation":[0,0,0.38268343,0.92387953]}"#,
    );
    let model = decode_static_model_glb(&glb(&json, data)).unwrap();
    let mesh = &model.parts[0].geometry;
    let [a, b, c] = std::array::from_fn(|i| Vec3::from_array(mesh.vertices[i].position));
    let diagonal = std::f32::consts::SQRT_2;
    assert!(a.abs_diff_eq(Vec3::new(-diagonal, 9.0 / diagonal, -12.0), 1.0e-6));
    assert!(
        Vec3::from_array(mesh.vertices[0].normal)
            .abs_diff_eq((b - a).cross(c - a).normalize(), 1.0e-6)
    );
}

#[test]
fn rejects_cycles_duplicate_roots_and_nodes_reached_twice() {
    let (_, data) = fixture_parts();
    for (scene, nodes) in [
        (r#"{"nodes":[0,0]}"#, r#"{"mesh":0}"#),
        (r#"{"nodes":[0]}"#, r#"{"children":[1,1]},{"mesh":0}"#),
        (
            r#"{"nodes":[0]}"#,
            r#"{"children":[1]},{"children":[2]},{"mesh":0,"children":[1]}"#,
        ),
        (
            r#"{"nodes":[0]}"#,
            r#"{"children":[1,2]},{"children":[3]},{"children":[3]},{"mesh":0}"#,
        ),
    ] {
        let json = scene_fixture(scene, nodes);
        assert!(matches!(
            decode_static_model_glb(&glb(&json, data)),
            Err(GlbError::Document(message)) if message == "scene references a node more than once"
        ));
    }
}

#[test]
fn rejects_a_scene_root_parented_by_a_node_outside_the_scene() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(r#"{"nodes":[1]}"#, r#"{"children":[1]},{"mesh":0}"#);
    assert!(matches!(
        decode_static_model_glb(&glb(&json, data)),
        Err(GlbError::Document(message)) if message == "scene lists a child as a root node"
    ));
}

#[test]
fn traverses_deep_hierarchies_without_recursive_stack_growth() {
    let (_, data) = fixture_parts();
    let depth = if cfg!(miri) { 16 } else { 2048 };
    let nodes = (1..depth)
        .map(|child| format!(r#"{{"children":[{child}],"translation":[1,0,0]}},"#))
        .chain([r#"{"mesh":0}"#.to_owned()])
        .collect::<String>();
    let json = scene_fixture(r#"{"nodes":[0]}"#, &nodes);
    let model = decode_static_model_glb(&glb(&json, data)).unwrap();
    assert_eq!(model.parts.len(), 1);
    assert_eq!(model.parts[0].node_index, depth - 1);
    assert_eq!(
        model.parts[0].geometry.vertices[0].position,
        [depth as f32, 2.0, -3.0]
    );
}

#[test]
fn winding_depends_on_all_ancestor_reflections() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(
        r#"{"nodes":[0]}"#,
        r#"{"children":[1],"scale":[-1,1,1]},
           {"mesh":0,"children":[2],"scale":[1,1,-1]},
           {"mesh":0,"scale":[1,-1,1]}"#,
    );
    let model = decode_static_model_glb(&glb(&json, data)).unwrap();
    let [even, odd] = model.parts.as_slice() else {
        panic!("expected two parts");
    };
    assert_eq!(even.geometry.indices, [0, 1, 2]);
    assert_eq!(odd.geometry.indices, [0, 2, 1]);
    for part in [even, odd] {
        let mesh = &part.geometry;
        let [a, b, c] = std::array::from_fn(|i| {
            Vec3::from_array(mesh.vertices[mesh.indices[i] as usize].position)
        });
        assert!(
            Vec3::from_array(mesh.vertices[0].normal)
                .abs_diff_eq((b - a).cross(c - a).normalize(), 1.0e-6)
        );
    }
}

#[test]
fn identifies_distinct_source_meshes_even_when_node_order_is_reversed() {
    let (_, data) = fixture_parts();
    let json = scene_fixture(r#"{"nodes":[1,0]}"#, r#"{"mesh":0},{"mesh":1}"#).replace(
        "\"indices\":3}]}]",
        "\"indices\":3}]},{\"primitives\":[{\"attributes\":{\"POSITION\":0,\"NORMAL\":1},\"indices\":3}]}]",
    );
    let model = decode_static_model_glb(&glb(&json, data)).unwrap();
    let [first, second] = model.parts.as_slice() else {
        panic!("expected one part per mesh");
    };
    assert_eq!(
        (first.node_index, first.mesh_index, first.primitive_index),
        (1, 1, 0)
    );
    assert_eq!(
        (second.node_index, second.mesh_index, second.primitive_index),
        (0, 0, 0)
    );
    assert_eq!(first.geometry.vertices[1].uv, [0.0; 2]);
    assert_eq!(second.geometry.vertices[1].uv, [0.0, 1.0]);
}

#[test]
fn normalizes_extreme_composed_normals_and_rejects_overflow() {
    let (_, data) = fixture_parts();
    let bytes = |depth| {
        let nodes = (1..=depth)
            .map(|child| format!(r#"{{"children":[{child}],"scale":[1,1e-30,1]}},"#))
            .chain([r#"{"mesh":0}"#.to_owned()])
            .collect::<String>();
        glb(&scene_fixture(r#"{"nodes":[0]}"#, &nodes), data)
    };
    let model = decode_static_model_glb(&bytes(8)).unwrap();
    let mesh = &model.parts[0].geometry;
    assert_eq!(mesh.vertices[0].position, [1.0, 0.0, -3.0]);
    assert_eq!(mesh.vertices[0].normal, [0.0, 1.0, 0.0]);
    assert!(matches!(
        decode_static_model_glb(&bytes(11)),
        Err(GlbError::Geometry("non-finite composed node transform"))
    ));
}
