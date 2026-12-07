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
