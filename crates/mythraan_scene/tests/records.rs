//! CPU checks for authored scene data and field metadata.

use std::any::TypeId;

use mythraan_core::prelude::AssetId;
use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};
use mythraan_reflect::{ReflectFields, TypeRegistry};
use mythraan_scene::{
    LocalTransformRecord, SCENE_FORMAT_VERSION, SceneDocument, SceneObject, SceneValidationError,
    TransformRecordError, register_scene_types,
};

fn object(id: u64) -> SceneObject {
    SceneObject {
        id,
        name: format!("Prop {id}"),
        transform: Transform::IDENTITY.into(),
        mesh: AssetId::from_bytes([1; 16]),
        material: AssetId::from_bytes([2; 16]),
    }
}

#[test]
fn document_preserves_order_and_the_id_allocation_sequence() {
    let objects = vec![object(10), object(2), object(7)];
    let document = SceneDocument::new(42, objects.clone()).unwrap();
    assert_eq!(document.format_version(), SCENE_FORMAT_VERSION);
    assert_eq!(document.next_local_id(), 42);
    assert_eq!(document.objects(), objects);

    let empty = SceneDocument::new(1, vec![]).unwrap();
    assert!(empty.objects().is_empty());
    assert_eq!(empty.next_local_id(), 1);
    let cleared = SceneDocument::new(u64::MAX, vec![]).unwrap();
    assert_eq!(cleared.next_local_id(), u64::MAX);
}

#[test]
fn rejects_zero_duplicate_and_unallocated_ids() {
    assert_eq!(
        SceneDocument::new(0, vec![]),
        Err(SceneValidationError::ZeroNextId)
    );
    for id in [0, 7, 8, u64::MAX] {
        assert_eq!(
            SceneDocument::new(7, vec![object(id)]),
            Err(SceneValidationError::InvalidObjectId {
                id,
                next_local_id: 7
            })
        );
    }
    assert_eq!(
        SceneDocument::new(7, vec![object(1), object(6), object(1)]),
        Err(SceneValidationError::DuplicateObjectId(1))
    );
}

#[test]
fn preserves_quaternion_and_scale_bits_on_valid_transform_conversion() {
    let authored = Transform {
        translation: Vec3::new(-0.0, -4.125, 13.875),
        rotation: -Quat::from_rotation_y(0.37),
        scale: Vec3::new(1.0, 0.025, 4.125),
    };
    let record = LocalTransformRecord::from(authored);
    let read = Transform::try_from(record).unwrap();
    assert_eq!(
        read.translation.to_array().map(f32::to_bits),
        record.position.map(f32::to_bits)
    );
    assert_eq!(
        read.rotation.to_array().map(f32::to_bits),
        record.rotation.map(f32::to_bits)
    );
    assert_eq!(
        read.scale.to_array().map(f32::to_bits),
        record.scale.map(f32::to_bits)
    );
}

#[test]
fn rejects_nonfinite_nonunit_and_singular_transforms_with_object_context() {
    let original = object(3);
    let valid = original.transform;
    for (transform, expected) in [
        (
            LocalTransformRecord {
                position: [f32::NAN, 0.0, 0.0],
                ..valid
            },
            TransformRecordError::Position,
        ),
        (
            LocalTransformRecord {
                rotation: [0.0; 4],
                ..valid
            },
            TransformRecordError::Rotation,
        ),
        (
            LocalTransformRecord {
                rotation: [0.0, 0.0, 0.0, 1.001],
                ..valid
            },
            TransformRecordError::Rotation,
        ),
        (
            LocalTransformRecord {
                rotation: [f32::INFINITY, 0.0, 0.0, 1.0],
                ..valid
            },
            TransformRecordError::Rotation,
        ),
        (
            LocalTransformRecord {
                scale: [1.0, -0.0, 1.0],
                ..valid
            },
            TransformRecordError::Scale,
        ),
        (
            LocalTransformRecord {
                scale: [1.0, 1.0, -1.0],
                ..valid
            },
            TransformRecordError::Scale,
        ),
        (
            LocalTransformRecord {
                scale: [1.0, 1.0, f32::INFINITY],
                ..valid
            },
            TransformRecordError::Scale,
        ),
    ] {
        let invalid = SceneObject {
            transform,
            ..original.clone()
        };
        assert_eq!(
            SceneDocument::new(4, vec![invalid]),
            Err(SceneValidationError::InvalidTransform {
                id: 3,
                source: expected
            })
        );
    }
}

#[test]
fn registers_the_file_fields_and_rechecks_reflected_edits() {
    let mut registry = TypeRegistry::new();
    register_scene_types(&mut registry).unwrap();
    for (id, names) in [
        (
            TypeId::of::<SceneDocument>(),
            &[
                "format_version",
                "next_local_id",
                "objects",
                "physics_roles",
                "physics_surfaces",
                "physics_masses",
            ][..],
        ),
        (
            TypeId::of::<SceneObject>(),
            &["id", "name", "transform", "mesh", "material"][..],
        ),
        (
            TypeId::of::<LocalTransformRecord>(),
            &["position", "rotation", "scale"][..],
        ),
    ] {
        let info = registry.get_by_id(id).unwrap();
        assert!(
            info.fields()
                .iter()
                .map(|field| field.name())
                .eq(names.iter().copied())
        );
    }
    let mut document = SceneDocument::new(2, vec![object(1)]).unwrap();
    let next = document
        .field_mut("next_local_id")
        .unwrap()
        .downcast_mut::<u64>()
        .unwrap();
    *next = 1;
    assert_eq!(
        document.validate(),
        Err(SceneValidationError::InvalidObjectId {
            id: 1,
            next_local_id: 1
        })
    );
}
