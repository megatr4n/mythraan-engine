use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use super::*;

const PIXELS: [u8; 8] = [37, 109, 153, 41, 190, 11, 86, 255];

fn rgba_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&PIXELS, 2, 1, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn png_role_preserves_rgba8_samples() {
    let bytes = rgba_png();
    for role in [TextureRole::Srgb, TextureRole::Linear] {
        let texture = decode_texture(&bytes, role).unwrap();
        assert_eq!(texture.extent(), [2, 1]);
        assert_eq!(texture.role(), role);
        assert_eq!(texture.rgba8(), &PIXELS);
    }
}

#[test]
fn png_rgb_expands_to_opaque_rgba() {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&[37, 109, 153], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    let texture = decode_texture(&bytes, TextureRole::Linear).unwrap();
    assert_eq!(texture.rgba8(), &[37, 109, 153, 255]);
}

#[test]
fn jpeg_decodes_to_opaque_rgba_for_both_roles() {
    let mut bytes = Vec::new();
    let color = [45_u8, 110, 173];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100)
        .encode([color, color].as_flattened(), 2, 1, ExtendedColorType::Rgb8)
        .unwrap();

    let srgb = decode_texture(&bytes, TextureRole::Srgb).unwrap();
    let linear = decode_texture(&bytes, TextureRole::Linear).unwrap();
    assert_eq!(srgb.extent(), [2, 1]);
    assert_eq!(srgb.role(), TextureRole::Srgb);
    assert_eq!(linear.role(), TextureRole::Linear);
    assert_eq!(srgb.rgba8(), linear.rgba8());
    assert_eq!(srgb.rgba8().len(), 8);
    for pixel in srgb.rgba8().as_chunks::<4>().0 {
        for (&sample, expected) in pixel[..3].iter().zip(color) {
            assert!(sample.abs_diff(expected) <= 3, "{pixel:?}");
        }
        assert_eq!(pixel[3], 255);
    }
}

#[test]
fn jpeg_rejects_truncated_header() {
    assert!(matches!(
        decode_texture(JPEG_SIGNATURE, TextureRole::Srgb),
        Err(TextureDecodeError::Decode(_))
    ));
}

#[test]
fn png_grayscale_alpha_expands_to_rgba() {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&[68, 129], 1, 1, ExtendedColorType::La8)
        .unwrap();
    let texture = decode_texture(&bytes, TextureRole::Linear).unwrap();
    assert_eq!(texture.rgba8(), &[68, 68, 68, 129]);
}

#[test]
fn png_reduces_sixteen_bit_channels_to_rgba8() {
    let pixels = [0x0000_u16, 0x4040, 0xffff, 0x8080].map(u16::to_ne_bytes);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(pixels.as_flattened(), 1, 1, ExtendedColorType::Rgba16)
        .unwrap();
    let texture = decode_texture(&bytes, TextureRole::Linear).unwrap();
    assert_eq!(texture.rgba8(), &[0, 64, 255, 128]);
}
