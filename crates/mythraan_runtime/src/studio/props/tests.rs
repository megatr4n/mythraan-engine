use super::*;
use crate::{
    STUDIO_CUBE_MESH_ID, StudioCollider, StudioColliderRole, StudioPropSnapshot,
    StudioSceneRequest, StudioSceneResponse, studio_outliner,
};
use mythraan_assets::{GlbLoadError, load_glb_metadata};
use mythraan_math::transform::Transform;
use mythraan_scene::SceneDocument;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const MODEL: &str = "cantilever.glb";
const FIXTURE: &[u8] = include_bytes!("../../../examples/walkthrough/data/cantilever.glb");

#[test]
fn imported_models_cannot_use_the_reserved_sphere_id() {
    let error = check_model_id(crate::STUDIO_SPHERE_MESH_ID).unwrap_err();
    assert!(error.to_string().contains("reserved Studio asset ID"));
}

#[test]
fn textured_import_reuses_upload_preserves_other_placement_and_retries_failures() {
    let project = textured_project();
    let mount = Arc::new(DirVfs::new(&project.0).unwrap());
    let path = "signal-panel/panel.gltf";
    let (mut world, mut catalog, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let before = studio_outliner(&world);
    assert!(
        props
            .import_textured(&mut world, &mount, "missing.gltf", |_| panic!(
                "missing source uploaded"
            ))
            .is_err()
    );
    assert!(
        props
            .import_textured(&mut world, &mount, path, |_| {
                Err((
                    mythraan_render::scene::ModelUploadStage::Mesh(2),
                    GpuError::InvalidDescriptor("test rejection"),
                ))
            })
            .is_err()
    );
    assert_eq!(studio_outliner(&world), before);
    let first = props
        .import_textured(&mut world, &mount, path, |parts| {
            assert_eq!(parts.len(), 2);
            assert!(parts[0].base.base_color_texture.is_none());
            assert!(parts[1].base.base_color_texture.is_some());
            Ok(parts
                .into_iter()
                .map(|part| {
                    (
                        catalog.insert_mesh(part.base.mesh),
                        catalog.insert_material(part.base.material),
                    )
                })
                .collect())
        })
        .unwrap();
    let import = |props: &mut StudioProps, world: &mut World| {
        props
            .import_textured(world, &mount, path, |_| panic!("cached source uploaded"))
            .unwrap()
    };
    let other = import(&mut props, &mut world);
    let identity = mythraan_assets::load_gltf_metadata(&mount, path).unwrap();
    assert_eq!(identity.import(), mythraan_assets::AssetImport::StaticGltf);
    let mut rows = studio_outliner(&world);
    assert!(matches!(
        props.document_request(&mut world, &mut rows, StudioSceneRequest::Snapshot),
        Ok(StudioSceneResponse::Snapshot(document))
            if document.objects().iter().filter(|object| object.mesh == identity.asset_id()).count() == 2
    ));
    let other_transform = *world.get::<Transform>(other).unwrap();
    let mut edit = StudioPropSnapshot::capture(&world, first).unwrap();
    for _ in 0..5 {
        assert!(edit.remove(&mut world));
        assert_eq!(studio_outliner(&world).len(), before.len() + 1);
        assert_eq!(world.get::<Transform>(other), Some(&other_transform));
        assert!(edit.restore(&mut world).is_some());
        assert_eq!(studio_outliner(&world).len(), before.len() + 2);
    }
    assert!(edit.remove(&mut world));
    let moved = "signal-panel/renamed.gltf";
    for suffix in ["", ".meta"] {
        fs::rename(
            project.0.join(format!("{path}{suffix}")),
            project.0.join(format!("{moved}{suffix}")),
        )
        .unwrap();
    }
    let third = props
        .import_textured(&mut world, &mount, moved, |_| {
            panic!("identified source uploaded again")
        })
        .unwrap();
    assert_eq!(
        mythraan_assets::load_gltf_metadata(&mount, moved).unwrap(),
        identity
    );
    assert_ne!(world.get::<Transform>(third), Some(&other_transform));
    assert_eq!(props.textured.len(), 1);
    for entity in [third, other] {
        assert!(
            StudioPropSnapshot::capture(&world, entity)
                .unwrap()
                .remove(&mut world)
        );
    }
    assert!(matches!(
        props.document_request(&mut world, &mut rows, StudioSceneRequest::Snapshot),
        Ok(StudioSceneResponse::Snapshot(document)) if document.objects().len() == before.len()
    ));
    assert!(props.textured_mount().is_some());
}

fn textured_project() -> Project {
    let project = Project::new();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples/walkthrough/data/signal-panel");
    let target = project.0.join("signal-panel");
    fs::create_dir(&target).unwrap();
    for file in ["panel.gltf", "mesh.bin", "plate.png"] {
        fs::copy(source.join(file), target.join(file)).unwrap();
    }
    project
}

#[test]
fn textured_scene_reopens_two_independent_placements_in_v1_order() {
    let project = textured_project();
    let mount = Arc::new(DirVfs::new(&project.0).unwrap());
    let path = "signal-panel/panel.gltf";
    add_test_packed_map(&project, path);
    fs::copy(
        project.0.join("signal-panel/plate.png"),
        project.0.join("signal-panel/surface.png"),
    )
    .unwrap();
    let (mut world, mut resources, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let first = props
        .import_textured(&mut world, &mount, path, |parts| {
            let rest = &parts[1].surface;
            assert_eq!((rest.metallic, rest.roughness), (0.0, 1.0));
            assert_eq!(
                rest.texture.as_ref().unwrap().pixels.role(),
                mythraan_assets::TextureRole::Linear
            );
            Ok(parts
                .into_iter()
                .map(|part| {
                    (
                        resources.insert_mesh(part.base.mesh),
                        resources.insert_material(part.base.material),
                    )
                })
                .collect())
        })
        .unwrap();
    props.add(&mut world, StudioProp::Cube).unwrap();
    let second = props
        .import_textured(&mut world, &mount, path, |_| {
            panic!("unexpected duplicate upload")
        })
        .unwrap();
    for (entity, translation, scale) in [
        (first, Vec3::new(-2.0, 0.7, 1.5), Vec3::new(1.0, 2.0, 1.0)),
        (second, Vec3::new(2.1, 0.0, -0.25), Vec3::new(2.0, 0.5, 1.5)),
    ] {
        *world.get_mut::<Transform>(entity).unwrap() = Transform {
            translation,
            scale,
            ..Transform::IDENTITY
        };
    }
    let mut rows = studio_outliner(&world);
    let StudioSceneResponse::Snapshot(saved) = props
        .document_request(&mut world, &mut rows, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a V1 snapshot");
    };
    let id = mythraan_assets::load_gltf_metadata(&mount, path)
        .unwrap()
        .asset_id();
    assert_eq!(saved.format_version(), 1);
    assert_eq!(
        saved
            .objects()
            .iter()
            .filter(|object| object.mesh == id)
            .count(),
        2
    );
    assert!(!saved.to_ron().unwrap().contains(path));
    let scene_path = "reopened.scene.ron";
    saved.save(&mount, scene_path).unwrap();
    let saved_bytes = fs::read(project.0.join(scene_path)).unwrap();
    let moved = "signal-panel/renamed.gltf";
    for suffix in ["", ".meta"] {
        fs::rename(
            project.0.join(format!("{path}{suffix}")),
            project.0.join(format!("{moved}{suffix}")),
        )
        .unwrap();
    }

    let fresh_mount = Arc::new(DirVfs::new(&project.0).unwrap());
    let document = SceneDocument::load(&fresh_mount, scene_path).unwrap();
    let candidate = StudioProps::load_project_document(&fresh_mount, &document).unwrap();
    let mut resources = candidate.resources;
    let mut reopened_props = candidate.props;
    let [model] = candidate
        .models
        .try_into()
        .unwrap_or_else(|_| panic!("expected exactly one upload"));
    assert_eq!((model.id, model.path.as_str()), (id, moved));
    assert_eq!(model.parts.len(), 2);
    assert!(model.parts[1].base.base_color_texture.is_some());
    let surface = &model.parts[1].surface;
    assert_eq!((surface.metallic, surface.roughness), (0.0, 1.0));
    let packed = surface.texture.as_ref().unwrap();
    assert_eq!(packed.pixels.role(), mythraan_assets::TextureRole::Linear);
    assert_eq!(
        packed.pixels.rgba8(),
        model.parts[1]
            .base
            .base_color_texture
            .as_ref()
            .unwrap()
            .pixels
            .rgba8(),
    );
    let handles = model
        .parts
        .into_iter()
        .map(|part| {
            let part = part.base;
            let material = match part.base_color_texture {
                Some(texture) => resources.insert_textured_material(part.material, texture),
                None => resources.insert_material(part.material),
            };
            (resources.insert_mesh(part.mesh), material)
        })
        .collect();
    reopened_props.remember_model(model.id, model.bounds, handles);
    let mut reopened = reopened_props.restore_document(&document).unwrap();
    let before = studio_outliner(&reopened);
    let mut rows = before.clone();
    let StudioSceneResponse::Snapshot(restored) = reopened_props
        .document_request(&mut reopened, &mut rows, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected the restored snapshot");
    };
    assert_eq!(restored.to_ron().unwrap(), saved.to_ron().unwrap());
    assert_eq!(reopened.query::<&MeshRef>().count(), 9);
    let mut copies = before.iter().filter(|(entity, _)| {
        crate::studio_edit::textured_asset_id(&reopened, *entity) == Some(id)
    });
    let first = copies.next().unwrap().0;
    let other = copies.next().unwrap().0;
    let other_transform = *reopened.get::<Transform>(other).unwrap();

    fs::remove_file(project.0.join("signal-panel/surface.png")).unwrap();
    let error = StudioProps::load_project_document(&fresh_mount, &document)
        .err()
        .unwrap();
    assert!(error.to_string().contains("surface.png"));
    assert_eq!(studio_outliner(&reopened), before);
    assert_eq!(fs::read(project.0.join(scene_path)).unwrap(), saved_bytes);

    let reuse = reopened_props
        .import_textured(&mut reopened, &fresh_mount, moved, |_| {
            panic!("reopened asset uploaded again")
        })
        .unwrap();
    assert!(
        StudioPropSnapshot::capture(&reopened, reuse)
            .unwrap()
            .remove(&mut reopened)
    );
    assert!(
        StudioPropSnapshot::capture(&reopened, first)
            .unwrap()
            .remove(&mut reopened)
    );
    assert_eq!(reopened.get::<Transform>(other), Some(&other_transform));
    assert_eq!(reopened.query::<&MeshRef>().count(), 7);
}

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mythraan-test-import-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join(MODEL), FIXTURE).unwrap();
        Self(path)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_reserved_id_in_an_import_sidecar_cannot_shadow_the_builtin_sphere() {
    assert_reserved_mesh(crate::STUDIO_SPHERE_MESH_ID, |world, entity| {
        world.get::<crate::StudioSphere>(entity).is_some()
    });
}

#[test]
fn a_reserved_id_in_an_import_sidecar_cannot_shadow_the_builtin_capsule() {
    assert_reserved_mesh(crate::STUDIO_CAPSULE_MESH_ID, |world, entity| {
        world.get::<crate::StudioCapsule>(entity).is_some()
    });
}

fn assert_reserved_mesh(id: AssetId, has_marker: impl FnOnce(&World, Entity) -> bool) {
    use mythraan_assets::{AssetImport, AssetMetadata};
    use mythraan_scene::SceneObject;

    let project = Project::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let sidecar = AssetMetadata::new(id, AssetImport::StaticGlb)
        .unwrap()
        .to_ron()
        .unwrap();
    fs::write(project.0.join(format!("{MODEL}.meta")), sidecar).unwrap();
    let doc = SceneDocument::new(
        2,
        vec![SceneObject {
            id: 1,
            name: "Builtin".into(),
            transform: Transform::IDENTITY.into(),
            mesh: id,
            material: STUDIO_NEUTRAL_MATERIAL_ID,
        }],
    )
    .unwrap();
    let mut catalog = StudioProps::load_project_document(&mount, &doc).unwrap();
    let mut world = catalog.props.restore_document(&doc).unwrap();
    let object = studio_outliner(&world)[0].0;
    assert!(has_marker(&world, object));
    assert!(world.get::<ImportedStudioMesh>(object).is_none());
    let error = catalog
        .props
        .import_glb(&mut world, &mount, MODEL, |_| {
            panic!("reserved ID reached the renderer")
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("reserved Studio asset ID"),
        "{error}"
    );
    assert_eq!(studio_outliner(&world).len(), 1);
}

#[test]
fn runtime_import_uses_one_mesh_for_all_parts_and_keeps_its_id_on_restore() {
    let project = Project::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let (mut world, mut catalog, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let before = studio_outliner(&world);
    let object = props
        .import_glb(&mut world, &mount, MODEL, |mesh| {
            assert_eq!(mesh.indices.len(), 5 * 36 * 2);
            assert_eq!(mesh.vertices.len(), 5 * 24 * 32);
            let source = mythraan_assets::decode_static_model_glb(FIXTURE).unwrap();
            let expected = 24 + u16::try_from(source.parts[1].geometry.indices[0]).unwrap();
            assert_eq!(&mesh.indices[36 * 2..36 * 2 + 2], &expected.to_le_bytes());
            Ok(catalog.insert_mesh(mesh))
        })
        .unwrap();
    let id = load_glb_metadata(&mount, MODEL).unwrap().asset_id();
    assert_eq!(world.get::<ImportedStudioMesh>(object).unwrap().id, id);
    assert_eq!(studio_outliner(&world).len(), before.len() + 1);
    let mut outliner = studio_outliner(&world);
    let StudioSceneResponse::Snapshot(saved) = props
        .document_request(&mut world, &mut outliner, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a scene snapshot");
    };
    assert_eq!(saved.format_version(), 1);
    assert_eq!(saved.objects().last().unwrap().mesh, id);
    assert_eq!(saved.objects().first().unwrap().mesh, STUDIO_CUBE_MESH_ID);

    let mut placement = StudioPropSnapshot::capture(&world, object).unwrap();
    assert!(placement.remove(&mut world));
    assert_eq!(studio_outliner(&world), before);
    assert!(matches!(
        props.document_request(&mut world, &mut outliner, StudioSceneRequest::Snapshot),
        Ok(StudioSceneResponse::Snapshot(_))
    ));
    let restored = placement.restore(&mut world).unwrap();
    assert_ne!(object, restored);
    assert_eq!(world.get::<ImportedStudioMesh>(restored).unwrap().id, id);
    assert!(
        catalog
            .mesh(world.get::<MeshRef>(restored).unwrap())
            .is_some()
    );
    let duplicate = props
        .import_glb(&mut world, &mount, MODEL, |_| {
            panic!("cached mesh was uploaded twice")
        })
        .unwrap();
    assert_ne!(duplicate, restored);
    assert_eq!(world.get::<ImportedStudioMesh>(duplicate).unwrap().id, id);
}

#[test]
fn runtime_import_failure_does_not_change_the_live_objects_or_consume_a_placement_id() {
    let project = Project::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let (mut world, mut catalog, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let before = studio_outliner(&world);
    let first_id = props.next_id;
    fs::write(project.0.join("invalid.glb"), b"not a GLB").unwrap();
    for path in ["missing.glb", "invalid.glb", "../cantilever.glb"] {
        assert!(
            props
                .import_glb(&mut world, &mount, path, |_| panic!(
                    "invalid source reached the renderer"
                ))
                .is_err()
        );
    }
    assert!(
        props
            .import_glb(&mut world, &mount, MODEL, |_| Err(
                GpuError::InvalidDescriptor("injected upload failure")
            ))
            .is_err()
    );
    assert_eq!(studio_outliner(&world), before);
    assert_eq!(props.next_id, first_id);
    assert!(props.imported.is_empty());
    assert!(!project.0.join("invalid.glb.meta").exists());
    let object = props
        .import_glb(&mut world, &mount, MODEL, |mesh| {
            Ok(catalog.insert_mesh(mesh))
        })
        .unwrap();
    assert_eq!(world.get::<StudioId>(object).unwrap().local, first_id);
}

#[test]
fn reopens_a_saved_scene_after_moving_its_model_and_preserves_live_state_if_the_source_is_missing()
{
    let project = Project::new();
    let mount = DirVfs::new(&project.0).unwrap();
    let (mut live, mut catalog, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut live).unwrap();
    let first = props
        .import_glb(&mut live, &mount, MODEL, |mesh| {
            Ok(catalog.insert_mesh(mesh))
        })
        .unwrap();
    props
        .import_glb(&mut live, &mount, MODEL, |_| panic!("already uploaded"))
        .unwrap();
    *live.get_mut::<Transform>(first).unwrap() = Transform {
        translation: Vec3::new(-1.0, 0.5, 2.5),
        rotation: mythraan_math::glam::Quat::from_rotation_y(0.35),
        scale: Vec3::new(1.25, 0.5, 0.9),
    };
    let placement_id = live.get::<StudioId>(first).unwrap().local;
    let before_collider =
        StudioCollider::authored(&live, first, StudioColliderRole::Static).unwrap();
    let asset = load_glb_metadata(&mount, MODEL).unwrap().asset_id();
    let mut objects = studio_outliner(&live);
    let StudioSceneResponse::Snapshot(saved) = props
        .document_request(&mut live, &mut objects, StudioSceneRequest::Snapshot)
        .unwrap()
    else {
        panic!("expected a scene snapshot");
    };
    saved.save(&mount, "reopen.scene.ron").unwrap();
    assert!(!saved.to_ron().unwrap().contains(MODEL));
    fs::create_dir(project.0.join("models")).unwrap();
    let relocated = "models/relocated.GLB";
    let old_sidecar = format!("{MODEL}.meta");
    let new_sidecar = format!("{relocated}.meta");
    let metadata_bytes = mount.read_bounded(&old_sidecar, 4096).unwrap();
    fs::rename(project.0.join(MODEL), project.0.join(relocated)).unwrap();
    fs::rename(project.0.join(&old_sidecar), project.0.join(&new_sidecar)).unwrap();

    let fresh_mount = DirVfs::new(&project.0).unwrap();
    let document = SceneDocument::load(&fresh_mount, "reopen.scene.ron").unwrap();
    let candidate = StudioProps::load_project_document(&fresh_mount, &document).unwrap();
    assert!(candidate.models.is_empty());
    let resources = candidate.resources;
    let mut reopened_props = candidate.props;
    let mut reopened = reopened_props.restore_document(&document).unwrap();
    let mut restored_outliner = studio_outliner(&reopened);
    let restored_placement = restored_outliner
        .iter()
        .find_map(|(entity, _)| {
            (reopened.get::<StudioId>(*entity)?.local == placement_id).then_some(*entity)
        })
        .unwrap();
    let restored_collider =
        StudioCollider::authored(&reopened, restored_placement, StudioColliderRole::Static)
            .unwrap();
    assert_eq!(restored_collider.shape, before_collider.shape);
    let StudioSceneResponse::Snapshot(restored) = reopened_props
        .document_request(
            &mut reopened,
            &mut restored_outliner,
            StudioSceneRequest::Snapshot,
        )
        .unwrap()
    else {
        panic!("expected a scene snapshot");
    };
    assert_eq!(restored.to_ron().unwrap(), saved.to_ron().unwrap());
    assert_eq!(reopened_props.imported.len(), 1);
    let (mesh_ref, bounds) = reopened_props.imported.get(&asset).unwrap();
    let model = resources.mesh(mesh_ref).unwrap();
    assert_eq!(model.bounds, *bounds);
    assert_eq!(model.indices.len(), 5 * 36 * 2);
    assert_eq!(
        fresh_mount.read_bounded(&new_sidecar, 4096).unwrap(),
        metadata_bytes
    );

    fs::remove_file(project.0.join(relocated)).unwrap();
    let error = StudioProps::load_project_document(&fresh_mount, &document)
        .err()
        .expect("missing model should prevent a candidate world");
    assert!(matches!(
        error.downcast_ref::<GlbLoadError>(),
        Some(GlbLoadError::Read { path, source })
            if path == relocated && source.kind() == io::ErrorKind::NotFound
    ));
    assert!(live.is_alive(first));
    assert_eq!(studio_outliner(&live), objects);
}

#[test]
fn pbr_studio_rejects_a_missing_packed_map_before_assigning_an_identity() {
    let project = textured_project();
    let mount = Arc::new(DirVfs::new(&project.0).unwrap());
    let path = "signal-panel/panel.gltf";
    add_test_packed_map(&project, path);
    let (mut world, _, _) = super::super::scene::Mode::Editor.setup().unwrap();
    let mut props = StudioProps::new(&mut world).unwrap();
    let before = studio_outliner(&world);
    let error = props
        .import_textured(&mut world, &mount, path, |_| {
            panic!("missing packed map reached the upload")
        })
        .unwrap_err();
    assert!(error.to_string().contains("surface.png"), "{error}");
    assert!(!project.0.join("signal-panel/panel.gltf.meta").exists());
    assert_eq!(studio_outliner(&world), before);
}

fn add_test_packed_map(project: &Project, path: &str) {
    let path = project.0.join(path);
    let manifest = fs::read_to_string(&path).unwrap();
    let manifest = manifest
        .replacen(
            "\"baseColorTexture\": {\n          \"index\": 0",
            "\"metallicRoughnessTexture\": { \"index\": 0 },\n        \"baseColorTexture\": {\n          \"index\": 1",
            1,
        )
        .replacen("\"source\": 0", "\"source\": 1", 1)
        .replacen("\"textures\": [", "\"textures\": [ { \"sampler\": 0, \"source\": 0 },", 1)
        .replacen("\"images\": [", "\"images\": [ { \"uri\": \"surface.png\" },", 1);
    fs::write(path, manifest).unwrap();
}
