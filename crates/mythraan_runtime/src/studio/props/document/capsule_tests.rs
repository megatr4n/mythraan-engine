use super::*;
use crate::{STUDIO_CAPSULE_MESH_ID, StudioCapsule, StudioTarget};
use mythraan_math::glam::{Quat, Vec3};

pub(in crate::studio) fn capsule_document() -> SceneDocument {
    let ramp = SceneDocument::from_ron(include_bytes!("ramp-v4.scene.ron")).unwrap();
    let ramp_pose = Transform::try_from(ramp.objects()[0].transform).unwrap();
    let mut objects = ramp.objects().to_vec();
    objects.push(SceneObject {
        id: 3,
        name: "Capsule 7".into(),
        transform: Transform {
            translation: ramp_pose.translation + ramp_pose.rotation * Vec3::new(-1.0, 0.556, 0.0),
            rotation: ramp_pose.rotation * Quat::from_rotation_x(1.4),
            ..Transform::IDENTITY
        }
        .into(),
        mesh: STUDIO_CAPSULE_MESH_ID,
        material: STUDIO_NEUTRAL_MATERIAL_ID,
    });
    SceneDocument::new(4, objects)
        .unwrap()
        .with_physics_roles([
            (1, ScenePhysicsRole::Static),
            (2, ScenePhysicsRole::Dynamic),
            (3, ScenePhysicsRole::Dynamic),
        ])
        .unwrap()
        .with_physics_surfaces([
            (2, ScenePhysicsSurface::new(0.5, 0.1).unwrap()),
            (3, ScenePhysicsSurface::new(0.5, 0.0).unwrap()),
        ])
        .unwrap()
        .with_physics_masses([(2, ScenePhysicsMass::new(0.421875).unwrap())])
        .unwrap()
}

#[test]
fn capsule_snapshot_round_trips_v4_and_rejects_an_invalid_replacement() {
    let valid = capsule_document();
    let canonical = valid.to_ron().unwrap();
    let (mut world, resources, _) = super::super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut rows = studio_outliner(&world);
    props
        .document_request(
            &mut world,
            &mut rows,
            StudioSceneRequest::Replace(valid.clone()),
        )
        .unwrap();
    let capsule = rows[2].0;
    let mesh = resources
        .mesh(world.get::<MeshRef>(capsule).unwrap())
        .unwrap();
    assert_eq!(mesh.bounds.max.y, 0.75);
    assert!(world.get::<StudioCapsule>(capsule).is_some());
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);

    let target = StudioTarget::capture(&world, capsule).unwrap();
    let before = rows.clone();
    let invalid = valid
        .with_physics_roles([
            (1, ScenePhysicsRole::Static),
            (2, ScenePhysicsRole::Dynamic),
            (3, ScenePhysicsRole::Lift),
        ])
        .unwrap();
    let error = props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Replace(invalid))
        .unwrap_err()
        .to_string();
    assert!(error.contains("object 3") && error.contains("capsule role"));
    assert_eq!(rows, before);
    assert_eq!(target.resolve(&world), Some(capsule));
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);

    world.get_mut::<Transform>(capsule).unwrap().scale.x = 2.0;
    assert!(
        props
            .snapshot(&world)
            .unwrap_err()
            .to_string()
            .contains("unit capsule scale")
    );
    world.get_mut::<Transform>(capsule).unwrap().scale = Vec3::ONE;
    world.insert(capsule, ScenePhysicsRole::Static).unwrap();
    assert!(
        props
            .snapshot(&world)
            .unwrap_err()
            .to_string()
            .contains("capsule role")
    );
    world.insert(capsule, ScenePhysicsRole::Dynamic).unwrap();
    world
        .insert(capsule, ScenePhysicsMass::new(1.0).unwrap())
        .unwrap();
    assert!(
        props
            .snapshot(&world)
            .unwrap_err()
            .to_string()
            .contains("automatic capsule mass")
    );
    world.remove::<ScenePhysicsMass>(capsule).unwrap();
    world.remove::<ScenePhysicsRole>(capsule).unwrap();
    let off = props.snapshot(&world).unwrap();
    assert_eq!(off.format_version(), 4);
    assert!(off.physics_roles().get(&3).is_none());
    assert_eq!(off.objects()[2].mesh, STUDIO_CAPSULE_MESH_ID);
}
