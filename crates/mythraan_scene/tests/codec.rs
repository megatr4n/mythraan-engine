//! Round-trip and validation checks for the scene file codec.

use mythraan_core::prelude::AssetId;
use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};
use mythraan_reflect::ReflectFields;
use mythraan_scene::{
    SceneCodecError, SceneDocument, SceneObject, SceneValidationError, TransformRecordError,
};

const STUDIO_V1: &str = include_str!("data/studio-v1.scene.ron");

#[test]
fn opens_the_v1_fixture_and_rewrites_the_same_canonical_bytes() {
    let document = SceneDocument::from_ron(STUDIO_V1.as_bytes()).unwrap();
    assert_eq!(document.next_local_id(), 19);
    let [wall, pillar] = document.objects() else {
        panic!("expected two props")
    };
    assert_eq!((wall.id, pillar.id), (12, 3));
    assert_eq!(wall.name, "Wall \"West\"");
    assert_eq!(wall.transform.position, [-2.75, 0.5, 4.0]);
    assert_eq!(wall.transform.rotation, [0.5; 4]);
    assert_eq!(wall.transform.scale, [2.0, 1.0, 0.25]);
    assert_eq!(wall.mesh, pillar.mesh);
    assert_ne!(wall.material, pillar.material);
    assert_eq!(pillar.transform.position[2].to_bits(), (-0.0_f32).to_bits());
    assert_eq!(document.to_ron().unwrap(), STUDIO_V1);
}

#[test]
fn strict_scene_loading_rejects_corruption_inside_an_object() {
    let invalid_scale = STUDIO_V1.replacen("scale: (2.0, 1.0, 0.25)", "scale: (2.0, 1.0, 0.0)", 1);
    assert!(matches!(
        SceneDocument::from_ron(invalid_scale.as_bytes()),
        Err(SceneCodecError::Invalid(
            SceneValidationError::InvalidTransform {
                id: 12,
                source: TransformRecordError::Scale
            }
        ))
    ));

    let duplicate = STUDIO_V1.replacen("id: 3,", "id: 12,", 1);
    assert!(matches!(
        SceneDocument::from_ron(duplicate.as_bytes()),
        Err(SceneCodecError::Invalid(
            SceneValidationError::DuplicateObjectId(12)
        ))
    ));

    for (old, new) in [
        ("01010101-0101-0101-0101-010101010101", "broken-id"),
        ("scale:", "scal:"),
        ("id: 3,", "id: 3, obsolete: true,"),
    ] {
        let corrupt = STUDIO_V1.replacen(old, new, 1);
        let Err(SceneCodecError::Parse(error)) = SceneDocument::from_ron(corrupt.as_bytes()) else {
            panic!("expected a parse error for {new}");
        };
        assert!(error.span.start.line > 1);
    }
}

#[test]
fn round_trip_preserves_object_order_asset_ids_and_exact_transform_bits() {
    let transform = Transform {
        translation: Vec3::new(-0.0, -0.1251, 17.758),
        rotation: -Quat::from_rotation_x(0.37),
        scale: Vec3::new(0.125, 1.1, 87.0),
    };
    let wall = SceneObject {
        id: 7,
        name: "Wall \"West\"".to_owned(),
        mesh: AssetId::from_bytes([1; 16]),
        material: AssetId::from_bytes([2; 16]),
        transform: transform.into(),
    };
    let cube = SceneObject {
        id: 1,
        name: "Cube".to_owned(),
        transform: Transform::IDENTITY.into(),
        ..wall.clone()
    };
    let original = SceneDocument::new(12, vec![wall, cube]).unwrap();
    let text = original.to_ron().unwrap();
    assert!(text.ends_with('\n'));
    let decoded = SceneDocument::from_ron(text.as_bytes()).unwrap();
    assert_eq!(decoded, original);
    assert_eq!(decoded.to_ron().unwrap(), text);
    let stored = decoded.objects()[0].transform;
    assert_eq!(
        stored.position.map(f32::to_bits),
        transform.translation.to_array().map(f32::to_bits)
    );
    assert_eq!(
        stored.rotation.map(f32::to_bits),
        transform.rotation.to_array().map(f32::to_bits)
    );
    assert_eq!(
        stored.scale.map(f32::to_bits),
        transform.scale.to_array().map(f32::to_bits)
    );
}

#[test]
fn accepts_an_empty_scene_with_a_preserved_allocation_sequence() {
    let bytes = b"(format_version: 1, next_local_id: 43, objects: [])";
    let document = SceneDocument::from_ron(bytes).unwrap();
    assert!(document.objects().is_empty());
    assert_eq!(document.next_local_id(), 43);
    assert_eq!(
        SceneDocument::from_ron(document.to_ron().unwrap().as_bytes()).unwrap(),
        document
    );
}

#[test]
fn rejects_invalid_values_on_load_and_after_reflected_edits_on_save() {
    let input = b"(format_version: 1, next_local_id: 0, objects: [])";
    assert!(matches!(
        SceneDocument::from_ron(input),
        Err(SceneCodecError::Invalid(SceneValidationError::ZeroNextId))
    ));
    let mut document = SceneDocument::new(2, vec![]).unwrap();
    let next = document
        .field_mut("next_local_id")
        .unwrap()
        .downcast_mut::<u64>()
        .unwrap();
    *next = 0;
    assert!(matches!(
        document.to_ron(),
        Err(SceneCodecError::Invalid(SceneValidationError::ZeroNextId))
    ));
}

#[test]
fn reports_unsupported_versions_even_when_the_scene_body_changes() {
    let old = b"(format_version: 0, next_local_id: 1, objects: [])";
    let future = br#"(
        nodes: [(stable_key: "future", props: [Position(5.0, 8.0, 11.0)])],
        format_version: 2,
    )"#;
    for (bytes, expected) in [(old.as_slice(), 0), (future.as_slice(), 2)] {
        assert!(
            matches!(SceneDocument::from_ron(bytes), Err(SceneCodecError::Invalid(SceneValidationError::UnsupportedVersion(version))) if version == expected)
        );
    }
}

#[test]
fn reports_parse_errors_for_missing_version_unknown_fields_and_damaged_ron() {
    for source in [
        "(next_local_id: 1, objects: [])",
        "(format_version: 1, format_version: 2, next_local_id: 1, objects: [])",
        "(format_version: 1, next_local_id: 1, objects: [], obects: [])",
        "(format_version: 2, next_local_id: 1, objects: [",
        "(format_version: 1, next_local_id: 1, objects: []) trailing",
    ] {
        assert!(
            matches!(
                SceneDocument::from_ron(source.as_bytes()),
                Err(SceneCodecError::Parse(_))
            ),
            "{source}"
        );
    }
}
