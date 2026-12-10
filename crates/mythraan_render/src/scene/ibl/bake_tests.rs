use super::*;

#[test]
fn cube_faces_share_directions_along_edges() {
    assert_eq!(
        (0..6)
            .map(|face| cube_direction(face, 0.0, 0.0))
            .collect::<Vec<_>>(),
        [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
    );
    for t in [-1.0, -0.25, 0.0, 0.75, 1.0] {
        assert_eq!(cube_direction(0, -1.0, t), cube_direction(4, 1.0, t));
        assert_eq!(cube_direction(0, t, -1.0), cube_direction(2, 1.0, -t));
        assert_eq!(cube_direction(4, t, 1.0), cube_direction(3, t, -1.0));
    }
}

#[test]
fn normalized_diffuse_reconstructs_constant_radiance() {
    let color = Vec3::new(0.28, 0.40, 0.07);
    let sh = diffuse_sh(|_| color, 256);
    for direction in [Vec3::X, -Vec3::Y, Vec3::Z, Vec3::ONE.normalize()] {
        let recovered: Vec3 = sh
            .iter()
            .zip(sh_basis(direction))
            .map(|(rgb, basis)| *rgb * basis)
            .sum();
        assert!(
            (recovered - color).abs().max_element() < 0.001,
            "{direction} {recovered}"
        );
    }
}

#[test]
fn environment_bake_is_deterministic_and_packs_mips_and_lut() {
    let first = bake(4, 64, 16);
    let second = bake(4, 64, 16);
    assert_eq!(first.cube, second.cube);
    assert_eq!(first.lut, second.lut);
    assert_eq!(first.sh, second.sh);
    assert_eq!(first.cube.len(), (16 + 4 + 1) * 24);
    assert_eq!(first.lut.len(), LUT_EDGE * LUT_EDGE * 4);
    assert!(
        first
            .lut
            .chunks_exact(4)
            .all(|pixel| pixel[2..] == [0, 255])
    );
    assert_eq!(mip_roughness(0, 7), 0.0);
    assert_eq!(mip_roughness(6, 7), 1.0);
    for roughness in [0.0, 0.3, 0.8, 1.0] {
        for nv in [0.01, 0.5, 1.0] {
            let result = integrate_brdf(nv, roughness, 64);
            assert!(result.into_iter().all(|value| (0.0..=1.0).contains(&value)));
        }
    }
}

#[test]
fn studio_environment_reuses_the_baked_data() {
    assert_eq!(CUBE_EDGE, 64);
    assert_eq!(CUBE_MIPS, 7);
    if !cfg!(miri) {
        let first = studio_bake();
        assert!(std::ptr::eq(first, studio_bake()));
        assert_eq!(first.cube.len(), 131_064);
    }
}
