use super::*;
use crate::StudioCapsule;
use mythraan_math::glam::Quat;
use mythraan_scene::{SceneObject, ScenePhysicsMass, ScenePhysicsSurface};

const CAPSULE: AssetId = AssetId::from_bytes([
    0x1b, 0x74, 0x08, 0x28, 0xf7, 0x47, 0x4f, 0x08, 0xbf, 0x69, 0x13, 0xe4, 0x88, 0x4f, 0x51, 0x43,
]);

fn mixed(
    role: Option<ScenePhysicsRole>,
    scale: Vec3,
    explicit_capsule_mass: bool,
) -> SceneDocument {
    let objects = [
        (
            1,
            "Renamed capsule",
            CAPSULE,
            Transform {
                translation: Vec3::Y * 1.25,
                rotation: Quat::from_rotation_x(1.4),
                scale,
            },
        ),
        (2, "Capsule 1", STUDIO_CUBE_MESH_ID, Transform::IDENTITY),
    ]
    .map(|(id, name, mesh, transform)| SceneObject {
        id,
        name: name.into(),
        transform: transform.into(),
        mesh,
        material: STUDIO_NEUTRAL_MATERIAL_ID,
    });
    SceneDocument::new(3, objects.into())
        .unwrap()
        .with_physics_roles(role.map(|role| (1, role)))
        .unwrap()
        .with_physics_surfaces([(1, ScenePhysicsSurface::new(0.7, 0.2).unwrap())])
        .unwrap()
        .with_physics_masses([(
            if explicit_capsule_mass { 1 } else { 2 },
            ScenePhysicsMass::new(2.0).unwrap(),
        )])
        .unwrap()
}

#[test]
fn capsule_v4_resolves_its_render_mesh_and_physics_by_asset_id() {
    for role in [Some(ScenePhysicsRole::Dynamic), None] {
        let document = mixed(role, Vec3::ONE, false);
        assert_eq!(document.format_version(), 4);
        let reopened = SceneDocument::from_ron(document.to_ron().unwrap().as_bytes()).unwrap();
        let (world, resources) = studio_world_from_document(&reopened).unwrap();
        let rows = crate::studio_outliner(&world);
        let capsule = rows[0].0;
        let cube = rows[1].0;
        assert!(world.get::<StudioCapsule>(capsule).is_some());
        assert!(world.get::<StudioCapsule>(cube).is_none());
        assert_eq!(world.get::<StudioId>(capsule).unwrap().local, 1);
        assert_eq!(
            world.get::<Transform>(capsule).copied(),
            Some(Transform::try_from(reopened.objects()[0].transform).unwrap())
        );
        assert_eq!(world.get::<ScenePhysicsRole>(capsule).copied(), role);
        assert_eq!(
            world.get::<ScenePhysicsSurface>(capsule),
            ScenePhysicsSurface::new(0.7, 0.2).as_ref()
        );
        assert_eq!(world.get::<ScenePhysicsMass>(capsule), None);
        assert_eq!(
            world.get::<ScenePhysicsMass>(cube),
            ScenePhysicsMass::new(2.0).as_ref()
        );
        let mesh = resources
            .mesh(world.get::<MeshRef>(capsule).unwrap())
            .unwrap();
        assert_eq!(mesh.bounds.max, Vec3::new(0.30, 0.75, 0.30));
    }
}

#[test]
fn capsule_v4_rejects_invalid_scale_role_and_explicit_mass() {
    let dynamic = Some(ScenePhysicsRole::Dynamic);
    for (document, setting) in [
        (mixed(dynamic, Vec3::splat(2.0), false), "scale"),
        (
            mixed(Some(ScenePhysicsRole::Static), Vec3::ONE, false),
            "role",
        ),
        (
            mixed(Some(ScenePhysicsRole::Lift), Vec3::ONE, false),
            "role",
        ),
        (mixed(dynamic, Vec3::ONE, true), "mass"),
    ] {
        let error = studio_world_from_document(&document)
            .err()
            .expect("invalid capsule")
            .to_string();
        assert!(
            error.contains("object 1") && error.contains("capsule") && error.contains(setting),
            "{error}"
        );
    }
}
