use super::*;
use crate::{
    STUDIO_CAPSULE_MESH_ID, StudioCapsule, StudioPropSnapshot, StudioSceneRequest,
    StudioSceneResponse, StudioTarget, studio_outliner,
};
use mythraan_scene::{SceneDocument, ScenePhysicsMass};

#[test]
fn added_capsule_keeps_its_asset_and_identity_through_history_and_reopen() {
    let (mut world, resources, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let mut rows = studio_outliner(&world);
    let control = SceneDocument::from_ron(include_bytes!("document/ramp-v4.scene.ron")).unwrap();
    props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Replace(control))
        .unwrap();
    let (capsule, name) = props.add_capsule(&mut world).unwrap();
    assert_eq!(name, "Capsule 1");
    let pose = *world.get::<Transform>(capsule).unwrap();
    assert_eq!(pose.translation.y, 0.75);
    assert_eq!(pose.scale, Vec3::ONE);
    assert_eq!(world.get::<StudioId>(capsule).unwrap().local, 3);
    assert_eq!(
        world.get::<ScenePhysicsRole>(capsule),
        Some(&ScenePhysicsRole::Dynamic)
    );
    assert_eq!(world.get::<ScenePhysicsMass>(capsule), None);

    let target = StudioTarget::capture(&world, capsule).unwrap();
    let mut edit = StudioPropSnapshot::capture(&world, capsule).unwrap();
    assert!(edit.remove(&mut world));
    let reused = world.spawn().unwrap();
    assert_eq!(reused.index(), capsule.index());
    assert_ne!(reused, capsule);
    for _ in 0..2 {
        let restored = edit.restore(&mut world).unwrap();
        assert_eq!(target.resolve(&world), Some(restored));
        assert!(world.get::<StudioCapsule>(restored).is_some());
        assert!(world.get::<StudioCapsule>(reused).is_none());
        assert!(edit.remove(&mut world));
    }
    edit.restore(&mut world).unwrap();

    let StudioSceneResponse::Snapshot(document) = props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a snapshot");
    };
    assert_eq!(document.format_version(), 4);
    assert_eq!(document.objects()[2].mesh, STUDIO_CAPSULE_MESH_ID);
    let document = SceneDocument::from_ron(document.to_ron().unwrap().as_bytes()).unwrap();
    props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Replace(document))
        .unwrap();
    let old = rows[2].0;
    let (new, name) = props.add_capsule(&mut world).unwrap();
    assert_eq!(name, "Capsule 2");
    assert_eq!(world.get::<StudioId>(new).unwrap().local, 4);
    let mesh = |entity| {
        resources
            .mesh(world.get::<MeshRef>(entity).unwrap())
            .unwrap()
    };
    assert!(std::ptr::eq(mesh(old), mesh(new)));
}

#[test]
fn adding_a_capsule_preserves_both_physics_demo_fixtures() {
    use super::super::{physics_demo::PhysicsDemo, scene::Mode};

    for demo in [PhysicsDemo::Sphere, PhysicsDemo::Capsule] {
        let (mut world, _, _) = Mode::PhysicsDemo(demo).setup().unwrap();
        let mut props = StudioProps::new(&mut world).unwrap();
        let before = studio_outliner(&world);
        assert!(props.add_capsule(&mut world).is_err());
        assert_eq!(studio_outliner(&world), before);
    }
}
