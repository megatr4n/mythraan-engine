use super::*;
use mythraan_math::glam::Vec3;
use mythraan_scene::{SceneObject, ScenePhysicsMass, ScenePhysicsSurface};

const SPHERE_MESH: AssetId = AssetId::from_bytes([
    0x76, 0xd4, 0x8b, 0x84, 0x3a, 0xb8, 0x49, 0xd9, 0x98, 0x19, 0x49, 0x35, 0x6e, 0x82, 0xe1, 0xaf,
]);

fn document(scale: Vec3, role: ScenePhysicsRole, mass: bool) -> SceneDocument {
    let sphere = SceneObject {
        id: 3,
        name: "Renamed ball".into(),
        transform: Transform {
            translation: Vec3::Y,
            scale,
            ..Transform::IDENTITY
        }
        .into(),
        mesh: SPHERE_MESH,
        material: STUDIO_NEUTRAL_MATERIAL_ID,
    };
    let cube = SceneObject {
        id: 1,
        name: "Sphere 1".into(),
        transform: Transform::IDENTITY.into(),
        mesh: STUDIO_CUBE_MESH_ID,
        material: STUDIO_NEUTRAL_MATERIAL_ID,
    };
    let masses = [(
        if mass { 3 } else { 1 },
        ScenePhysicsMass::new(2.0).unwrap(),
    )];
    SceneDocument::new(4, vec![sphere, cube])
        .unwrap()
        .with_physics_roles([(3, role)])
        .unwrap()
        .with_physics_surfaces([(3, ScenePhysicsSurface::new(0.7, 0.2).unwrap())])
        .unwrap()
        .with_physics_masses(masses)
        .unwrap()
}

#[test]
fn v4_resolves_a_sphere_by_asset_id_and_preserves_the_cuboid_mass() {
    let authored = document(Vec3::ONE, ScenePhysicsRole::Dynamic, false);
    assert_eq!(authored.format_version(), 4);
    let reopened = SceneDocument::from_ron(authored.to_ron().unwrap().as_bytes()).unwrap();
    let (world, resources) = studio_world_from_document(&reopened).unwrap();
    let objects = crate::studio_outliner(&world);
    let sphere = objects[0].0;
    let cube = objects[1].0;
    assert_eq!(objects[0].1, "Renamed ball");
    assert!(world.get::<crate::StudioSphere>(sphere).is_some());
    assert!(world.get::<crate::StudioSphere>(cube).is_none());
    assert_eq!(world.get::<StudioId>(sphere).unwrap().local, 3);
    assert_eq!(world.get::<Transform>(sphere).unwrap().translation, Vec3::Y);
    assert_eq!(
        world.get::<ScenePhysicsRole>(sphere),
        Some(&ScenePhysicsRole::Dynamic)
    );
    assert_eq!(
        world.get::<ScenePhysicsSurface>(sphere),
        ScenePhysicsSurface::new(0.7, 0.2).as_ref()
    );
    assert!(world.get::<ScenePhysicsMass>(sphere).is_none());
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube),
        ScenePhysicsMass::new(2.0).as_ref()
    );
    let mesh = resources
        .mesh(world.get::<MeshRef>(sphere).unwrap())
        .unwrap();
    assert!(mesh.vertices.len() > Mesh::unit_cube().vertices.len());
    assert_eq!(mesh.bounds.max, Vec3::splat(0.5));
}

#[test]
fn v4_rejects_invalid_sphere_scale_role_and_explicit_mass() {
    for (document, field) in [
        (
            document(Vec3::splat(2.0), ScenePhysicsRole::Dynamic, false),
            "scale",
        ),
        (document(Vec3::ONE, ScenePhysicsRole::Static, false), "role"),
        (document(Vec3::ONE, ScenePhysicsRole::Lift, false), "role"),
        (document(Vec3::ONE, ScenePhysicsRole::Dynamic, true), "mass"),
    ] {
        let error = studio_world_from_document(&document)
            .err()
            .expect("invalid sphere");
        let message = error.to_string();
        assert!(
            message.contains("object 3") && message.contains(field),
            "{message}"
        );
    }
}
