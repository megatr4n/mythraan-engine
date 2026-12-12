use super::*;
use crate::{StudioPropSnapshot, StudioSphere, StudioTarget, studio_outliner};
use mythraan_scene::SceneDocument;

#[test]
fn added_sphere_keeps_its_asset_and_local_id_through_undo_and_reopen() {
    let (mut world, resources, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut rows = studio_outliner(&world);
    let control = SceneDocument::from_ron(include_bytes!("document/ramp-v4.scene.ron")).unwrap();
    props
        .document_request(
            &mut world,
            &mut rows,
            crate::StudioSceneRequest::Replace(control),
        )
        .unwrap();

    let (sphere, name) = props.add_sphere(&mut world).unwrap();
    assert_eq!(name, "Sphere 1");
    assert_eq!(world.get::<StudioId>(sphere).unwrap().local, 3);
    assert_eq!(world.get::<Transform>(sphere).unwrap().scale, Vec3::ONE);
    assert_eq!(
        world.get::<ScenePhysicsRole>(sphere),
        Some(&ScenePhysicsRole::Dynamic)
    );
    assert!(world.get::<StudioSphere>(sphere).is_some());
    let target = StudioTarget::capture(&world, sphere).unwrap();
    let mut snapshot = StudioPropSnapshot::capture(&world, sphere).unwrap();
    assert!(snapshot.remove(&mut world));
    let unrelated = world.spawn().unwrap();
    assert_ne!(unrelated, sphere);
    assert_eq!(unrelated.index(), sphere.index());
    let restored = snapshot.restore(&mut world).unwrap();
    assert_eq!(target.resolve(&world), Some(restored));
    assert!(world.get::<StudioSphere>(restored).is_some());
    assert!(world.get::<StudioSphere>(unrelated).is_none());

    let crate::StudioSceneResponse::Snapshot(saved) = props
        .document_request(&mut world, &mut rows, crate::StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a scene snapshot")
    };
    assert_eq!(saved.objects()[2].mesh, crate::STUDIO_SPHERE_MESH_ID);
    assert_eq!(saved.format_version(), 4);
    let reopened = SceneDocument::from_ron(saved.to_ron().unwrap().as_bytes()).unwrap();
    props
        .document_request(
            &mut world,
            &mut rows,
            crate::StudioSceneRequest::Replace(reopened),
        )
        .unwrap();
    let old = rows[2].0;
    let (new, name) = props.add_sphere(&mut world).unwrap();
    assert_eq!(name, "Sphere 2");
    assert_eq!(world.get::<StudioId>(new).unwrap().local, 4);
    let mesh = |entity| {
        resources
            .mesh(world.get::<MeshRef>(entity).unwrap())
            .unwrap()
    };
    assert!(std::ptr::eq(mesh(old), mesh(new)));
}
