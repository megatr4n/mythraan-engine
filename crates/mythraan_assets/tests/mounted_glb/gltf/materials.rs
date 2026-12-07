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

const IMAGE: &str = "images/card colors.png";
const PIXELS: [u8; 8] = [41, 109, 197, 255, 204, 66, 36, 153];

fn texture_png() -> Vec<u8> {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&PIXELS, 2, 1, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn textured_fixture() -> (super::TestDirectory, json::Root) {
    let (project, mut document) = external_fixture();
    std::fs::create_dir(project.0.join("images")).unwrap();
    std::fs::write(project.0.join(IMAGE), texture_png()).unwrap();
    document
        .images
        .push(json::deserialize::from_str(r#"{"uri":"../images/card%20colors.png"}"#).unwrap());
    document
        .textures
        .push(json::deserialize::from_str(r#"{"source":0}"#).unwrap());
    document.materials.push(
        json::deserialize::from_str(r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}"#)
            .unwrap(),
    );
    document.meshes[0].primitives[0].material = Some(json::Index::new(0));
    write_manifest(&project, &document);
    (project, document)
}

#[test]
fn loads_srgb_pixels_once_for_shared_source_images() {
    let (project, mut document) = textured_fixture();
    let primitives = &mut document.meshes[0].primitives;
    primitives.push(primitives[0].clone());
    document
        .textures
        .push(json::deserialize::from_str(r#"{"source":0}"#).unwrap());
    document.materials.push(
        json::deserialize::from_str(r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":1}}}"#)
            .unwrap(),
    );
    primitives[1].material = Some(json::Index::new(1));
    write_manifest(&project, &document);
    let mount = DirVfs::new(&project.0).unwrap();
    let model = load_static_material_model_gltf(&mount, MODEL).unwrap();

    let first = model.parts[0].base_color_texture.as_ref().unwrap();
    let second = model.parts[1].base_color_texture.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(first, second));
    assert_eq!(first.role(), mythraan_assets::TextureRole::Srgb);
    assert_eq!(first.extent(), [2, 1]);
    assert_eq!(first.rgba8(), &PIXELS);
    assert_eq!(model.parts[0].base_color_factor, [1.0; 4]);
}

#[test]
fn verifies_uv_set_before_loading_a_referenced_texture() {
    let (project, mut document) = textured_fixture();
    let mount = DirVfs::new(&project.0).unwrap();
    let mut wrong_set = document.clone();
    wrong_set.materials[0]
        .pbr_metallic_roughness
        .base_color_texture
        .as_mut()
        .unwrap()
        .tex_coord = 1;
    document.meshes[0].primitives[0]
        .attributes
        .remove(&Checked::Valid(gltf::Semantic::TexCoords(0)));

    for incompatible in [&wrong_set, &document] {
        write_manifest(&project, incompatible);
        assert!(matches!(
            load_static_material_model_gltf(&mount, MODEL),
            Err(GltfMaterialError::Primitive {
                reason: "base color texture requires TEXCOORD_0",
                ..
            })
        ));
    }
}

#[test]
fn validates_image_paths_mime_and_remaining_encoded_budget() {
    use std::{fs, io::ErrorKind};

    let (project, mut document) = textured_fixture();
    let mount = DirVfs::new(&project.0).unwrap();
    document.images[0].uri = Some("../%2e%2e/escape.png".into());
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageSource { image: 0, .. })
    ));

    document.images[0].uri = Some("../images/card%20colors.png".into());
    document.images[0].mime_type = Some(json::image::MimeType("image/jpeg".into()));
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageSource { image: 0, .. })
    ));

    document.images[0].mime_type = None;
    write_manifest(&project, &document);
    let file = project.0.join(IMAGE);
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(16 * 1024 * 1024)
        .unwrap();
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageRead { path, source })
            if path == IMAGE && source.kind() == ErrorKind::FileTooLarge
    ));
    fs::remove_file(file).unwrap();
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageRead { path, source })
            if path == IMAGE && source.kind() == ErrorKind::NotFound
    ));
}
