use super::*;
use crate::{StudioProp, studio::scene::Mode};
use mythraan_core::{asset_id::AssetId, vfs::DirVfs};
use mythraan_math::{
    glam::{Quat, Vec3},
    transform::GlobalTransform,
};
use mythraan_render::scene::SceneResources;
use mythraan_scene::ScenePhysicsRole;

const RAMP_V4: &str = include_str!("ramp-v4.scene.ron");

#[test]
fn sphere_free_v4_keeps_contact_coefficients_and_mass_byte_exact() {
    let (mut world, _, mut props, mut outliner) = studio();
    let document = SceneDocument::from_ron(RAMP_V4.as_bytes()).unwrap();
    props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(document),
        )
        .unwrap();
    let cube = outliner[1].0;
    assert_eq!(
        world.get::<ScenePhysicsRole>(cube),
        Some(&ScenePhysicsRole::Dynamic)
    );
    assert_eq!(
        world.get::<ScenePhysicsMass>(cube).unwrap().kilograms(),
        0.421875
    );
    assert_eq!(
        world.get::<ScenePhysicsSurface>(cube),
        ScenePhysicsSurface::new(0.5, 0.1).as_ref()
    );
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), RAMP_V4);
}

fn v4_with_sphere(scale: Vec3) -> SceneDocument {
    let ramp = SceneDocument::from_ron(RAMP_V4.as_bytes()).unwrap();
    let mut objects = ramp.objects().to_vec();
    objects.push(SceneObject {
        id: 3,
        name: "Sphere 7".into(),
        transform: Transform {
            translation: Vec3::new(-0.74, 1.5, 0.0),
            scale,
            ..Transform::IDENTITY
        }
        .into(),
        mesh: crate::STUDIO_SPHERE_MESH_ID,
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
            (3, ScenePhysicsSurface::new(0.7, 0.0).unwrap()),
        ])
        .unwrap()
        .with_physics_masses([(2, ScenePhysicsMass::new(0.421875).unwrap())])
        .unwrap()
}

#[test]
fn v4_sphere_snapshot_and_candidate_replacement_preserve_scene_identity() {
    let (mut world, resources, mut props, mut outliner) = studio();
    let canonical = v4_with_sphere(Vec3::ONE).to_ron().unwrap();
    let valid = SceneDocument::from_ron(canonical.as_bytes()).unwrap();
    props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(valid),
        )
        .unwrap();
    let ball = outliner[2].0;
    let target = crate::StudioTarget::capture(&world, ball).unwrap();
    assert!(world.get::<crate::StudioSphere>(ball).is_some());
    assert!(
        resources
            .mesh(world.get::<MeshRef>(ball).unwrap())
            .is_some()
    );
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);
    let before = outliner.clone();
    assert!(
        props
            .document_request(
                &mut world,
                &mut outliner,
                StudioSceneRequest::Replace(v4_with_sphere(Vec3::splat(2.0)))
            )
            .is_err()
    );
    assert_eq!(outliner, before);
    assert_eq!(target.resolve(&world), Some(ball));
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);
    world.get_mut::<Transform>(ball).unwrap().scale.x = 2.0;
    let error = props.snapshot(&world).unwrap_err().to_string();
    assert!(
        error.contains("object 3") && error.contains("scale"),
        "{error}"
    );
}

#[test]
fn v4_project_catalog_opens_and_saves_sphere_without_imports() {
    let mount = DirVfs::new(".").unwrap();
    let document = v4_with_sphere(Vec3::ONE);
    let mut project = StudioProps::load_project_document(&mount, &document).unwrap();
    assert!(project.models.is_empty());
    let world = project.props.restore_document(&document).unwrap();
    let ball = studio_outliner(&world)[2].0;
    let mesh = project
        .resources
        .mesh(world.get::<MeshRef>(ball).unwrap())
        .unwrap();
    assert!(mesh.vertices.len() > mythraan_render::scene::Mesh::unit_cube().vertices.len());
    assert_eq!(
        project.props.snapshot(&world).unwrap().to_ron().unwrap(),
        document.to_ron().unwrap()
    );
}

fn studio() -> (World, SceneResources, StudioProps, Vec<(Entity, String)>) {
    let (mut world, resources, _) = Mode::Editor.setup().unwrap();
    let props = StudioProps::new(&mut world).unwrap();
    let outliner = studio_outliner(&world);
    (world, resources, props, outliner)
}

fn objects() -> Vec<SceneObject> {
    [(19, "Cube 9"), (4, "Loaded wall")]
        .into_iter()
        .map(|(id, name)| SceneObject {
            id,
            name: name.to_owned(),
            mesh: STUDIO_CUBE_MESH_ID,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
            transform: Transform {
                translation: Vec3::new(-0.0, 1.75, id as f32),
                rotation: -Quat::from_rotation_y(0.37),
                scale: Vec3::new(0.5, 0.25, 1.75),
            }
            .into(),
        })
        .collect()
}

#[test]
fn scene_bridge_preserves_document_order_exact_transforms_and_assets() {
    let (mut world, resources, mut props, mut outliner) = studio();
    let authored = SceneDocument::new(71, objects()).unwrap();
    let expected = authored.to_ron().unwrap();
    assert!(matches!(
        props.document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(authored.clone())
        ),
        Ok(StudioSceneResponse::Replaced)
    ));

    assert_eq!(
        outliner
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>(),
        ["Cube 9", "Loaded wall"]
    );
    for ((entity, _), object) in outliner.iter().zip(authored.objects()) {
        assert_eq!(world.get::<StudioId>(*entity).unwrap().local, object.id);
        let local = world.get::<Transform>(*entity).unwrap();
        assert_eq!(local.translation.x.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(
            world.get::<GlobalTransform>(*entity).unwrap().0,
            local.to_matrix()
        );
        assert!(
            resources
                .mesh(world.get::<MeshRef>(*entity).unwrap())
                .is_some()
        );
        assert!(
            resources
                .material(world.get::<MaterialRef>(*entity).unwrap())
                .is_some()
        );
    }
    let StudioSceneResponse::Snapshot(actual) = props
        .document_request(&mut world, &mut outliner, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a scene snapshot");
    };
    assert_eq!(actual.to_ron().unwrap(), expected);
    let (entity, name) = props.add(&mut world, StudioProp::Cube).unwrap();
    assert_eq!(name, "Cube 10");
    assert_eq!(world.get::<StudioId>(entity).unwrap().local, 71);
}

#[test]
fn physics_roles_survive_snapshot_and_replacement_by_local_object_id() {
    let (mut world, _, mut props, mut outliner) = studio();
    let document = SceneDocument::new(71, objects())
        .unwrap()
        .with_physics_roles([(4, ScenePhysicsRole::Lift), (19, ScenePhysicsRole::Dynamic)])
        .unwrap();
    let original = document.to_ron().unwrap();
    props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(document.clone()),
        )
        .unwrap();
    for (entity, _) in &outliner {
        let id = world.get::<StudioId>(*entity).unwrap().local;
        assert_eq!(
            world.get::<ScenePhysicsRole>(*entity),
            document.physics_roles().get(&id)
        );
    }
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), original);

    let mut invalid = objects();
    invalid[0].mesh = AssetId::from_bytes([0xce; 16]);
    let candidate = SceneDocument::new(71, invalid)
        .unwrap()
        .with_physics_roles([(19, ScenePhysicsRole::Static)])
        .unwrap();
    assert!(
        props
            .document_request(
                &mut world,
                &mut outliner,
                StudioSceneRequest::Replace(candidate),
            )
            .is_err()
    );
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), original);
}

#[test]
fn sphere_demo_scene_rejects_snapshots_without_affecting_standard_studio() {
    let (mut world, _, _) = Mode::PhysicsDemo(crate::studio::physics_demo::PhysicsDemo::Sphere)
        .setup()
        .unwrap();
    let props = StudioProps::new(&mut world).unwrap();
    let rows = studio_outliner(&world);
    assert_eq!(
        rows.iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>(),
        ["Ramp", "Ball", "Target Cube"]
    );
    let ball = rows[1].0;
    assert!(world.get::<crate::StudioSphere>(ball).is_some());
    assert_eq!(
        world.get::<ScenePhysicsRole>(ball),
        Some(&ScenePhysicsRole::Dynamic)
    );
    let error = props.snapshot(&world).unwrap_err();
    assert!(error.to_string().contains("persistable mesh asset"));

    let (world, _, props, _) = studio();
    assert_eq!(props.snapshot(&world).unwrap().format_version(), 1);
}

#[test]
fn physics_surfaces_follow_local_ids_and_reject_imported_placements() {
    use mythraan_scene::ScenePhysicsSurface;

    let (mut world, _, mut props, mut outliner) = studio();
    let original_targets = outliner.clone();
    let low = ScenePhysicsSurface::new(0.0, 0.6).unwrap();
    let high = ScenePhysicsSurface::new(0.8, 0.0).unwrap();
    let document = SceneDocument::new(71, objects())
        .unwrap()
        .with_physics_roles([(4, ScenePhysicsRole::Static)])
        .unwrap()
        .with_physics_surfaces([(4, high), (19, low)])
        .unwrap();
    let original = document.to_ron().unwrap();
    props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(document),
        )
        .unwrap();
    for ((entity, _), (local, surface)) in outliner.iter().zip([(19, low), (4, high)]) {
        assert_eq!(world.get::<StudioId>(*entity).unwrap().local, local);
        assert_eq!(world.get::<ScenePhysicsSurface>(*entity), Some(&surface));
    }
    assert_ne!(outliner, original_targets);
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), original);

    let active = outliner.clone();
    let mut invalid = objects();
    invalid[1].mesh = AssetId::from_bytes([0xce; 16]);
    let candidate = SceneDocument::new(71, invalid)
        .unwrap()
        .with_physics_surfaces([(4, high)])
        .unwrap();
    let error = props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(candidate),
        )
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "scene object 4 uses physics surface settings reserved for built-in props"
    );
    assert_eq!(outliner, active);
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), original);
}

#[test]
fn physics_masses_follow_local_ids_and_reject_imported_placements_atomically() {
    use mythraan_scene::ScenePhysicsMass;

    let (mut world, _, mut props, mut outliner) = studio();
    let original_targets = outliner.clone();
    let light = ScenePhysicsMass::new(0.125).unwrap();
    let heavy = ScenePhysicsMass::new(2.0).unwrap();
    let document = SceneDocument::new(71, objects())
        .unwrap()
        .with_physics_roles([(4, ScenePhysicsRole::Static)])
        .unwrap()
        .with_physics_masses([(4, heavy), (19, light)])
        .unwrap();
    let canonical = document.to_ron().unwrap();
    for _ in 0..2 {
        props
            .document_request(
                &mut world,
                &mut outliner,
                StudioSceneRequest::Replace(SceneDocument::from_ron(canonical.as_bytes()).unwrap()),
            )
            .unwrap();
        for ((entity, _), (local, mass)) in outliner.iter().zip([(19, light), (4, heavy)]) {
            assert_eq!(world.get::<StudioId>(*entity).unwrap().local, local);
            assert_eq!(world.get::<ScenePhysicsMass>(*entity), Some(&mass));
        }
        assert_ne!(outliner, original_targets);
        assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);
    }

    let active = outliner.clone();
    let mut invalid = objects();
    invalid[1].mesh = AssetId::from_bytes([0xce; 16]);
    let candidate = SceneDocument::new(71, invalid)
        .unwrap()
        .with_physics_masses([(4, heavy)])
        .unwrap();
    let error = props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(candidate),
        )
        .unwrap_err();
    assert!(matches!(error, StudioSceneError::ImportedPhysicsMass(4)));
    assert_eq!(outliner, active);
    assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), canonical);
}

#[test]
fn scene_bridge_rejects_unknown_assets_without_replacing_any_live_state() {
    let (mut world, _, mut props, mut outliner) = studio();
    let before = props.snapshot(&world).unwrap().to_ron().unwrap();
    let original_outliner = outliner.clone();
    let unknown = AssetId::from_bytes([0xff; 16]);
    for unknown_mesh in [true, false] {
        let mut bad = objects();
        if unknown_mesh {
            bad[1].mesh = unknown;
        } else {
            bad[1].material = unknown;
        }
        let request = StudioSceneRequest::Replace(SceneDocument::new(71, bad).unwrap());
        let error = props
            .document_request(&mut world, &mut outliner, request)
            .unwrap_err();
        match error {
            StudioSceneError::UnknownMesh { id: 4, asset } if unknown_mesh => {
                assert_eq!(asset, unknown)
            }
            StudioSceneError::UnknownMaterial { id: 4, asset } if !unknown_mesh => {
                assert_eq!(asset, unknown)
            }
            error => panic!("unexpected scene error: {error}"),
        }
        assert_eq!(props.snapshot(&world).unwrap().to_ron().unwrap(), before);
        assert_eq!(outliner, original_outliner);
    }
}

#[test]
fn scene_bridge_keeps_prop_templates_and_the_allocator_after_opening_an_empty_scene() {
    let (mut world, resources, mut props, mut outliner) = studio();
    let empty = SceneDocument::new(71, vec![]).unwrap();
    props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(empty.clone()),
        )
        .unwrap();
    assert!(outliner.is_empty());
    assert_eq!(props.snapshot(&world).unwrap(), empty);
    let (entity, name) = props.add(&mut world, StudioProp::Pillar).unwrap();
    assert_eq!(name, "Pillar 1");
    let new = props.snapshot(&world).unwrap();
    assert_eq!((new.objects()[0].id, new.next_local_id()), (71, 72));
    assert!(
        resources
            .mesh(world.get::<MeshRef>(entity).unwrap())
            .is_some()
    );
    assert!(
        resources
            .material(world.get::<MaterialRef>(entity).unwrap())
            .is_some()
    );
}

#[test]
fn scene_bridge_rejects_a_non_flat_or_incomplete_authored_prop() {
    let (mut world, _, props, outliner) = studio();
    let [parent, child, ..] = outliner.as_slice() else {
        panic!("expected at least two props");
    };
    world.set_parent(child.0, Some(parent.0)).unwrap();
    assert!(matches!(
        props.snapshot(&world),
        Err(StudioSceneError::Hierarchy(1))
    ));
    world.set_parent(child.0, None).unwrap();
    world.remove::<Transform>(child.0).unwrap();
    assert!(matches!(
        props.snapshot(&world),
        Err(StudioSceneError::MissingComponent {
            id: 2,
            component: "transform"
        })
    ));
}

#[test]
fn scene_file_round_trip_reopens_in_a_fresh_world() {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = loop {
        let suffix = NEXT.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("mythraan-studio-{}-{suffix}", std::process::id()));
        match fs::create_dir(&root) {
            Ok(()) => break TempDir(root),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("could not create a scene test directory: {error}"),
        }
    };
    const PATH: &str = "studio.scene.ron";

    let mount = DirVfs::new(&root.0).unwrap();
    let (mut source, _, mut source_props, mut source_outliner) = studio();
    source_props
        .document_request(
            &mut source,
            &mut source_outliner,
            StudioSceneRequest::Replace(SceneDocument::new(71, objects()).unwrap()),
        )
        .unwrap();
    let before = source_props.snapshot(&source).unwrap();
    before.save(&mount, PATH).unwrap();

    let (mut world, _, mut props, mut outliner) = studio();
    let saved = SceneDocument::load(&mount, PATH).unwrap();
    props
        .document_request(
            &mut world,
            &mut outliner,
            StudioSceneRequest::Replace(saved),
        )
        .unwrap();
    assert_eq!(
        props.snapshot(&world).unwrap().to_ron().unwrap(),
        before.to_ron().unwrap()
    );

    fs::write(root.0.join(PATH), b"invalid RON").unwrap();
    assert!(SceneDocument::load(&mount, PATH).is_err());
    assert_eq!(props.snapshot(&world).unwrap(), before);
}
