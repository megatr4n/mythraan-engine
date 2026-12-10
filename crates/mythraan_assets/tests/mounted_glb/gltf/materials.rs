use gltf::json::{self, material, validation::Checked};
use mythraan_assets::{
    GltfMaterialError, TextureFilter, TextureLoadError, TextureSampler, TextureWrap,
    load_static_material_model_gltf,
};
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
fn pbr_reads_factors_and_shares_images_only_within_the_same_sampling_role() {
    use mythraan_assets::{TextureRole, load_static_pbr_model_gltf};

    let (project, mut document) = textured_fixture();
    document
        .samplers
        .push(json::deserialize::from_str(r#"{"magFilter":9728,"wrapS":33071}"#).unwrap());
    document
        .textures
        .push(json::deserialize::from_str(r#"{"source":0,"sampler":0}"#).unwrap());
    document.materials[0] = json::deserialize::from_str(
        r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},
        "metallicRoughnessTexture":{"index":1},"metallicFactor":0,"roughnessFactor":0.625}}"#,
    )
    .unwrap();
    document.materials.push(
        json::deserialize::from_str(
            r#"{"pbrMetallicRoughness":{"metallicFactor":1,"roughnessFactor":0}}"#,
        )
        .unwrap(),
    );
    let primitives = &mut document.meshes[0].primitives;
    primitives.extend([
        primitives[0].clone(),
        primitives[0].clone(),
        primitives[0].clone(),
    ]);
    primitives[2].material = Some(json::Index::new(1));
    primitives[3].material = None;
    write_manifest(&project, &document);

    let mount = DirVfs::new(&project.0).unwrap();
    let model = load_static_pbr_model_gltf(&mount, MODEL).unwrap();
    let first = &model.parts[0];
    assert_eq!(
        (first.surface.metallic, first.surface.roughness),
        (0.0, 0.625)
    );
    let base = first.base.base_color_texture.as_ref().unwrap();
    let map = first.surface.texture.as_ref().unwrap();
    assert_eq!(base.pixels.role(), TextureRole::Srgb);
    assert_eq!(map.pixels.role(), TextureRole::Linear);
    assert_eq!(map.pixels.rgba8(), &PIXELS);
    assert_eq!(map.pixels.extent(), [2, 1]);
    assert_eq!(map.sampler.mag_filter, TextureFilter::Nearest);
    assert_eq!(map.sampler.wrap[0], TextureWrap::ClampToEdge);
    assert_ne!(base.sampler, map.sampler);
    assert!(std::sync::Arc::ptr_eq(
        &map.pixels,
        &model.parts[1].surface.texture.as_ref().unwrap().pixels,
    ));
    assert!(!std::sync::Arc::ptr_eq(&base.pixels, &map.pixels));
    for (part, roughness) in model.parts[2..].iter().zip([0.0, 1.0]) {
        assert_eq!(
            (part.surface.metallic, part.surface.roughness),
            (1.0, roughness)
        );
        assert!(part.surface.texture.is_none());
    }
}

#[test]
fn pbr_reports_factor_uv_and_packed_map_failures_without_affecting_legacy_import() {
    use mythraan_assets::load_static_pbr_model_gltf;

    let (project, mut document) = textured_fixture();
    let mount = DirVfs::new(&project.0).unwrap();
    for (json, reason) in [
        (r#"{"metallicFactor":-0.01}"#, "metallic factor"),
        (r#"{"roughnessFactor":1.01}"#, "roughness factor"),
        (
            r#"{"metallicRoughnessTexture":{"index":0,"texCoord":1}}"#,
            "metallic-roughness texture requires TEXCOORD_0",
        ),
    ] {
        document.materials[0].pbr_metallic_roughness = json::deserialize::from_str(json).unwrap();
        write_manifest(&project, &document);
        assert!(matches!(
            load_static_pbr_model_gltf(&mount, MODEL),
            Err(GltfMaterialError::Primitive { mesh: 0, primitive: 0, reason: error, .. })
                if error.contains(reason)
        ));
        assert!(load_static_material_model_gltf(&mount, MODEL).is_ok());
    }
    document.materials[0].pbr_metallic_roughness =
        json::deserialize::from_str(r#"{"metallicRoughnessTexture":{"index":0}}"#).unwrap();
    let mut missing_uv = document.clone();
    missing_uv.meshes[0].primitives[0]
        .attributes
        .remove(&Checked::Valid(gltf::Semantic::TexCoords(0)));
    write_manifest(&project, &missing_uv);
    assert!(matches!(
        load_static_pbr_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::Primitive {
            reason: "metallic-roughness texture requires TEXCOORD_0",
            ..
        })
    ));
    document.images[0].uri = Some("../%2e%2e/escape.png".into());
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_pbr_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageSource { image: 0, .. })
    ));
    document.images[0].uri = Some("../images/card%20colors.png".into());
    write_manifest(&project, &document);
    std::fs::OpenOptions::new()
        .write(true)
        .open(project.0.join(IMAGE))
        .unwrap()
        .set_len(16 * 1024 * 1024)
        .unwrap();
    assert!(matches!(
        load_static_pbr_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::Image(TextureLoadError::Read { path, source }))
            if path == IMAGE && source.kind() == std::io::ErrorKind::FileTooLarge
    ));
}

#[test]
fn shares_srgb_pixels_across_distinct_texture_samplers() {
    let (project, mut document) = textured_fixture();
    let primitives = &mut document.meshes[0].primitives;
    primitives.push(primitives[0].clone());
    document.samplers.push(
        json::deserialize::from_str(
            r#"{"minFilter":9984,"magFilter":9729,"wrapS":33071,"wrapT":33648}"#,
        )
        .unwrap(),
    );
    document
        .textures
        .push(json::deserialize::from_str(r#"{"source":0,"sampler":0}"#).unwrap());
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
    assert!(std::sync::Arc::ptr_eq(&first.pixels, &second.pixels));
    assert_eq!(first.pixels.role(), mythraan_assets::TextureRole::Srgb);
    assert_eq!(first.pixels.extent(), [2, 1]);
    assert_eq!(first.pixels.rgba8(), &PIXELS);
    assert_eq!(first.sampler, TextureSampler::default());
    assert_eq!(
        second.sampler,
        TextureSampler {
            wrap: [TextureWrap::ClampToEdge, TextureWrap::MirroredRepeat],
            min_filter: TextureFilter::Nearest,
            mag_filter: TextureFilter::Linear,
        }
    );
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
        Err(GltfMaterialError::Image(TextureLoadError::Read { path, source }))
            if path == IMAGE && source.kind() == ErrorKind::FileTooLarge
    ));
    fs::remove_file(file).unwrap();
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::Image(TextureLoadError::Read { path, source }))
            if path == IMAGE && source.kind() == ErrorKind::NotFound
    ));
}

#[test]
fn reads_an_image_from_only_its_declared_buffer_view() {
    use gltf::json::validation::USize64;

    let (project, mut document) = textured_fixture();
    let mut bytes = b"head".to_vec();
    let png = texture_png();
    bytes.extend_from_slice(&png);
    std::fs::write(project.0.join("models/pixels.bin"), &bytes).unwrap();
    let mut buffer = document.buffers[0].clone();
    buffer.uri = Some("pixels.bin".into());
    buffer.byte_length = USize64(bytes.len() as u64);
    let buffer_index = json::Index::new(document.buffers.len() as u32);
    document.buffers.push(buffer);
    let mut view = document.buffer_views[0].clone();
    view.buffer = buffer_index;
    view.byte_offset = Some(USize64(4));
    view.byte_length = USize64(png.len() as u64);
    view.byte_stride = None;
    view.target = None;
    let view_index = document.buffer_views.len();
    document.buffer_views.push(view);
    let external_image = document.images[0].clone();
    document.images[0].uri = None;
    document.images[0].buffer_view = Some(json::Index::new(view_index as u32));
    document.images[0].mime_type = Some(json::image::MimeType("image/png".into()));

    let mount = DirVfs::new(&project.0).unwrap();
    write_manifest(&project, &document);
    let model = load_static_material_model_gltf(&mount, MODEL).unwrap();
    let texture = model.parts[0].base_color_texture.as_ref().unwrap();
    assert_eq!(texture.pixels.role(), mythraan_assets::TextureRole::Srgb);
    assert_eq!(texture.pixels.rgba8(), &PIXELS);

    document.images[0].uri = external_image.uri;
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageSource { image: 0, .. })
    ));

    document.images[0].uri = None;
    document.images[0].mime_type = None;
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::ImageSource { image: 0, .. })
    ));

    document.images[0].mime_type = Some(json::image::MimeType("image/png".into()));
    document.buffer_views[view_index].byte_offset = Some(USize64(5));
    write_manifest(&project, &document);
    assert!(matches!(
        load_static_material_model_gltf(&mount, MODEL),
        Err(GltfMaterialError::Model(
            mythraan_assets::GltfLoadError::Decode { .. }
        ))
    ));
}
