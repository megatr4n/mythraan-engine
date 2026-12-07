use gltf::json::{self, material, validation::Checked};
use mythraan_assets::{GltfMaterialError, load_static_material_model_gltf};
use mythraan_core::vfs::DirVfs;

use super::{MODEL, external_fixture, write_manifest};

#[test]
fn preserves_baked_order_and_applies_authored_and_default_factors() {
    let (project, mut document) = external_fixture();
    let factor = [0.2, 0.5, 0.75, 0.25];
    document.materials.push(json::Material {
        pbr_metallic_roughness: material::PbrMetallicRoughness {
            base_color_factor: material::PbrBaseColorFactor(factor),
            ..Default::default()
        },
        ..Default::default()
    });
    document.materials.push(json::Material::default());
    let primitives = &mut document.meshes[0].primitives;
    primitives.push(primitives[0].clone());
    primitives.push(primitives[0].clone());
    primitives[0].material = Some(json::Index::new(0));
    primitives[2].material = Some(json::Index::new(1));
    write_manifest(&project, &document);

    let mount = DirVfs::new(&project.0).unwrap();
    let model = load_static_material_model_gltf(&mount, MODEL).unwrap();
    let geometry = mythraan_assets::load_static_model_gltf(&mount, MODEL).unwrap();
    assert_eq!(model.bounds, geometry.bounds);
    assert_eq!(model.parts.len(), 3);
    for ((part, expected), geometry) in model
        .parts
        .iter()
        .zip([factor, [1.0; 4], [1.0; 4]])
        .zip(geometry.parts)
    {
        assert_eq!(part.primitive, geometry);
        assert_eq!(part.base_color_factor, expected);
    }
}

#[test]
fn rejects_out_of_range_factors_and_nonopaque_materials() {
    let (project, mut document) = external_fixture();
    document.materials.push(json::Material::default());
    document.meshes[0].primitives[0].material = Some(json::Index::new(0));
    let mount = DirVfs::new(&project.0).unwrap();

    document.materials[0]
        .pbr_metallic_roughness
        .base_color_factor
        .0[2] = 1.01;
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::Primitive { path, mesh: 0, primitive: 0, reason })
            if path == MODEL && reason.contains("base color factor")
    ));

    document.materials[0] = json::Material::default();
    for mode in [material::AlphaMode::Mask, material::AlphaMode::Blend] {
        document.materials[0].alpha_mode = Checked::Valid(mode);
        write_manifest(&project, &document);
        assert!(matches!(
            load_static_material_model_gltf(&mount, MODEL),
            Err(GltfMaterialError::Primitive {
                reason: "only opaque materials are supported",
                ..
            })
        ));
    }
}
