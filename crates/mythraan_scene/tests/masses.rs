//! Compatibility and validation checks for authored mass overrides.

use mythraan_reflect::ReflectFields;
use mythraan_scene::{SceneCodecError, SceneDocument, SceneValidationError};

const V1: &str = include_str!("data/studio-v1.scene.ron");

fn v4(roles: &str, surfaces: &str, masses: &str) -> String {
    let header = format!(
        "format_version: 4, physics_roles: [{roles}], physics_surfaces: [{surfaces}], physics_masses: [{masses}],"
    );
    V1.replacen("format_version: 1,", &header, 1)
}

#[test]
fn scene_v4_writes_independent_masses_in_local_id_order() {
    let document = SceneDocument::from_ron(
        v4(
            "(3, Dynamic)",
            "(12, (friction: 0.8, restitution: 0.6))",
            "(12, 2.0), (3, 0.125)",
        )
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(document.format_version(), 4);
    let output = document.to_ron().unwrap();
    let masses = output.split_once("physics_masses:").unwrap().1;
    assert!(masses.find("(3, 0.125)").unwrap() < masses.find("(12, 2.0)").unwrap());
    let reopened = SceneDocument::from_ron(output.as_bytes()).unwrap();
    assert_eq!(reopened, document);
    assert_eq!(reopened.to_ron().unwrap(), output);
    assert_eq!(
        reopened.objects(),
        SceneDocument::from_ron(V1.as_bytes()).unwrap().objects()
    );
}

#[test]
fn clearing_the_last_mass_uses_the_applicable_legacy_format() {
    for (roles, surfaces, expected) in [
        ("", "", 1),
        ("(3, Dynamic)", "", 2),
        ("(3, Dynamic)", "(12, (friction: 0.8, restitution: 0.6))", 3),
    ] {
        let document =
            SceneDocument::from_ron(v4(roles, surfaces, "(12, 0.1), (3, 100.0)").as_bytes())
                .unwrap();
        let cleared = document.with_physics_masses([]).unwrap();
        assert_eq!(cleared.format_version(), expected);
        let legacy = cleared.to_ron().unwrap();
        assert!(!legacy.contains("physics_masses"));
        let reopened = SceneDocument::from_ron(legacy.as_bytes()).unwrap();
        assert_eq!(reopened, cleared);
        assert!(reopened.physics_masses().is_empty());
    }
}

#[test]
fn rejects_invalid_mass_records_and_mass_fields_in_legacy_schemas() {
    for (rows, expected) in [
        (
            "(3, 0.1), (3, 2.0)",
            SceneValidationError::DuplicatePhysicsMass(3),
        ),
        ("(7, 2.0)", SceneValidationError::OrphanPhysicsMass(7)),
        ("(3, 0.0)", SceneValidationError::InvalidPhysicsMass(3)),
        ("(3, 0.09)", SceneValidationError::InvalidPhysicsMass(3)),
        ("(3, 100.01)", SceneValidationError::InvalidPhysicsMass(3)),
        ("(3, NaN)", SceneValidationError::InvalidPhysicsMass(3)),
        ("(3, inf)", SceneValidationError::InvalidPhysicsMass(3)),
    ] {
        assert!(matches!(
            SceneDocument::from_ron(v4("", "", rows).as_bytes()),
            Err(SceneCodecError::Invalid(error)) if error == expected
        ));
    }
    for header in [
        "format_version: 1,",
        "format_version: 2, physics_roles: [(3, Dynamic)],",
        "format_version: 3, physics_roles: [], physics_surfaces: [(3, (friction: 0.8, restitution: 0.6))],",
    ] {
        let legacy = V1.replacen("format_version: 1,", header, 1);
        assert!(SceneDocument::from_ron(legacy.as_bytes()).is_ok());
        let with_mass =
            legacy.replacen(header, &format!("{header} physics_masses: [(3, 2.0)],"), 1);
        assert!(matches!(
            SceneDocument::from_ron(with_mass.as_bytes()),
            Err(SceneCodecError::Parse(_))
        ));
    }
}

#[test]
fn reflected_version_cannot_drop_explicit_masses() {
    let mut document = SceneDocument::from_ron(v4("", "", "(3, 2.0)").as_bytes()).unwrap();
    *document
        .field_mut("format_version")
        .unwrap()
        .downcast_mut::<u32>()
        .unwrap() = 3;
    assert!(matches!(
        document.to_ron(),
        Err(SceneCodecError::Invalid(
            SceneValidationError::PhysicsMassesRequireV4
        ))
    ));
}
