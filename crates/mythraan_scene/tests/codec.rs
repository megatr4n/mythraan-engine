//! Round-trip and validation checks for the scene file codec.

use mythraan_core::prelude::AssetId;
use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};
use mythraan_reflect::ReflectFields;
use mythraan_scene::{SceneCodecError, SceneDocument, SceneObject, SceneValidationError};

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
