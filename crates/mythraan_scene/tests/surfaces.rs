//! Round-trip and validation checks for authored contact coefficients.

use mythraan_scene::{SceneCodecError, SceneDocument};

const V1: &str = include_str!("data/studio-v1.scene.ron");

#[test]
fn canonical_v3_scene_bytes_stay_stable() {
    let fixture = V1
        .replacen("format_version: 1,", "format_version: 3,", 1)
        .strip_suffix(")\n")
        .unwrap()
        .to_owned()
        + concat!(
            "    physics_roles: [\n        (3, Dynamic),\n    ],\n",
            "    physics_surfaces: [\n",
            "        (3, (\n            friction: 0.8,\n",
            "            restitution: 0.6,\n        )),\n",
            "    ],\n)\n",
        );
    let document = SceneDocument::from_ron(fixture.as_bytes()).unwrap();
    assert_eq!(document.to_ron().unwrap(), fixture);
}

fn v3(roles: &str, surfaces: &str) -> String {
    let header =
        format!("format_version: 3, physics_roles: [{roles}], physics_surfaces: [{surfaces}],");
    V1.replacen("format_version: 1,", &header, 1)
}

#[test]
fn scene_v3_round_trips_independent_surfaces_in_local_id_order() {
    let decoded = SceneDocument::from_ron(
        v3(
            "(12, Lift), (3, Dynamic)",
            "(12, (friction: 0.8, restitution: 0.0)), (3, (friction: 0.0, restitution: 0.6))",
        )
        .as_bytes(),
    )
    .unwrap();
    let output = decoded.to_ron().unwrap();
    let surfaces = output.split_once("physics_surfaces:").unwrap().1;
    let low = surfaces.find("restitution: 0.6").unwrap();
    let high = surfaces.find("friction: 0.8").unwrap();
    assert!(low < high);
    assert_eq!(SceneDocument::from_ron(output.as_bytes()).unwrap(), decoded);
    assert_eq!(
        decoded.objects(),
        SceneDocument::from_ron(V1.as_bytes()).unwrap().objects()
    );
}

#[test]
fn default_surfaces_use_the_legacy_scene_formats() {
    let reset = v3("", "(12, (friction: 0.5, restitution: 0.0))");
    let decoded = SceneDocument::from_ron(reset.as_bytes()).unwrap();
    assert_eq!(decoded.format_version(), 1);
    assert_eq!(decoded.to_ron().unwrap(), V1);

    let reset = v3("(3, Dynamic)", "(12, (friction: 0.5, restitution: 0.0))");
    let decoded = SceneDocument::from_ron(reset.as_bytes()).unwrap();
    assert_eq!(decoded.format_version(), 2);
    let expected = V1.replacen(
        "format_version: 1,",
        "format_version: 2, physics_roles: [(3, Dynamic)],",
        1,
    );
    assert_eq!(
        decoded,
        SceneDocument::from_ron(expected.as_bytes()).unwrap()
    );
}

#[test]
fn invalid_surfaces_report_object_and_field() {
    for (rows, message) in [
        (
            "(12, (friction: 0.5, restitution: 0.0)), (12, (friction: 0.0, restitution: 1.0))",
            "duplicate physics surface for scene object 12",
        ),
        (
            "(7, (friction: 0.5, restitution: 0.0))",
            "physics surface refers to missing scene object 7",
        ),
        (
            "(3, (friction: -0.1, restitution: 0.0))",
            "invalid friction for scene object 3",
        ),
        (
            "(3, (friction: 0.5, restitution: 1.1))",
            "invalid restitution for scene object 3",
        ),
        (
            "(12, (friction: NaN, restitution: 0.0))",
            "invalid friction for scene object 12",
        ),
        (
            "(12, (friction: 0.5, restitution: inf))",
            "invalid restitution for scene object 12",
        ),
    ] {
        let error = SceneDocument::from_ron(v3("", rows).as_bytes()).unwrap_err();
        assert!(matches!(error, SceneCodecError::Invalid(_)), "{error}");
        assert!(error.to_string().contains(message), "{error}");
    }
    for invalid in [
        v3("", "(3, (friction: 0.5, restitution: 0.0, density: 1.0))"),
        v3("", "(3, (friction: 0.0))"),
        v3("", "").replacen("format_version: 3,", "format_version: 2,", 1),
    ] {
        assert!(matches!(
            SceneDocument::from_ron(invalid.as_bytes()),
            Err(SceneCodecError::Parse(_))
        ));
    }
}
