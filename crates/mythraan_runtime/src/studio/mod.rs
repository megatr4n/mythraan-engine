mod events;
mod glb_preview;
mod physics_demo;
mod props;
mod scene;
mod simulation;
mod walk_collision;
mod walk_controller;
mod window;

use crate::{StudioOptions, StudioOverlay};
use mythraan_core::vfs::DirVfs;
use std::{error::Error, ffi::OsString};

/// Runs the standalone viewer using the walkthrough example's command-line options.
pub fn run_walkthrough(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    if args == ["--help"] {
        println!("Usage: walkthrough [--courtyard | --light a|b] [--msaa off|4]");
        println!("       walkthrough --glb <path-relative-to-current-directory>");
        println!("       walkthrough --gltf <path-relative-to-current-directory>");
        return Ok(());
    }
    if let Some(preview) = preview_path(args)? {
        let mount = DirVfs::new(".")?;
        return window::run(
            load_preview(&mount, preview)?,
            false,
            None,
            StudioOptions::default(),
        );
    }
    let (mode, msaa4) = options(args)?;
    window::run(mode, msaa4, None, StudioOptions::default())
}

#[derive(Debug, PartialEq, Eq)]
enum PreviewPath<'a> {
    Glb(&'a str),
    Gltf(&'a str),
}

fn preview_path(args: &[OsString]) -> Result<Option<PreviewPath<'_>>, std::io::Error> {
    let Some(flag @ ("--glb" | "--gltf")) = args.first().and_then(|arg| arg.to_str()) else {
        return Ok(None);
    };
    if let [_, path] = args
        && let Some(path) = path.to_str()
        && !path.is_empty()
    {
        return Ok(Some(if flag == "--glb" {
            PreviewPath::Glb(path)
        } else {
            PreviewPath::Gltf(path)
        }));
    }
    Err(std::io::Error::other(format!(
        "expected {flag} <relative model path>"
    )))
}

/// Opens a Metal preview of a static GLB at a relative path under the mount.
///
/// # Errors
/// Returns an error if the model cannot be loaded, converted, or rendered.
pub fn run_glb_preview(mount: &DirVfs, path: &str) -> Result<(), Box<dyn Error>> {
    window::run(
        load_preview(mount, PreviewPath::Glb(path))?,
        false,
        None,
        StudioOptions::default(),
    )
}

fn load_preview(mount: &DirVfs, input: PreviewPath<'_>) -> Result<scene::Mode, Box<dyn Error>> {
    use glb_preview::PreviewModel;

    let preview = match input {
        PreviewPath::Glb(path) => {
            PreviewModel::Geometry(mythraan_assets::load_static_model_glb(mount, path)?)
        }
        PreviewPath::Gltf(path) => PreviewModel::Materials(
            mythraan_assets::load_static_material_model_gltf(mount, path)?,
        ),
    };
    Ok(scene::Mode::ModelPreview(preview))
}

pub(crate) fn launch_editor(
    overlay: Box<dyn StudioOverlay>,
    layout_preview: bool,
    options: StudioOptions,
) -> Result<(), Box<dyn Error>> {
    let mode = if layout_preview {
        scene::Mode::LayoutPreview
    } else {
        scene::Mode::Editor
    };
    window::run(mode, false, Some(overlay), options)
}

use physics_demo::PhysicsDemo;

pub(crate) fn launch_physics_demo(
    overlay: Box<dyn StudioOverlay>,
    capsule: bool,
) -> Result<(), Box<dyn Error>> {
    let demo = if capsule {
        PhysicsDemo::Capsule
    } else {
        PhysicsDemo::Sphere
    };
    window::run(
        scene::Mode::PhysicsDemo(demo),
        false,
        Some(overlay),
        StudioOptions::default(),
    )
}

fn options(args: &[std::ffi::OsString]) -> Result<(scene::Mode, bool), std::io::Error> {
    use scene::{Daylight, Mode};
    let mut mode = None;
    let mut msaa = None;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--courtyard") if mode.is_none() => mode = Some(Mode::Courtyard),
            Some("--light") if mode.is_none() => {
                mode = Some(Mode::Studio(
                    match args.next().and_then(|arg| arg.to_str()) {
                        Some("a") => Daylight::Low,
                        Some("b") => Daylight::Side,
                        _ => return Err(std::io::Error::other("expected --light a|b")),
                    },
                ));
            }
            Some("--msaa") if msaa.is_none() => {
                msaa = Some(match args.next().and_then(|arg| arg.to_str()) {
                    Some("off") => false,
                    Some("4") => true,
                    _ => return Err(std::io::Error::other("expected --msaa off|4")),
                });
            }
            _ => {
                return Err(std::io::Error::other(
                    "unknown or conflicting option; see --help",
                ));
            }
        }
    }
    Ok((
        mode.unwrap_or(Mode::Studio(Daylight::Side)),
        msaa.unwrap_or(false),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_preview_takes_one_utf8_path() {
        assert_eq!(
            preview_path(&["--glb", "models/fixture.glb"].map(Into::into)).unwrap(),
            Some(PreviewPath::Glb("models/fixture.glb"))
        );
        assert_eq!(
            preview_path(&["--gltf", "models/fixture.gltf"].map(Into::into)).unwrap(),
            Some(PreviewPath::Gltf("models/fixture.gltf"))
        );
        assert_eq!(preview_path(&["--courtyard".into()]).unwrap(), None);
        for flag in ["--glb", "--gltf"] {
            assert!(preview_path(&[flag.into()]).is_err());
            assert!(preview_path(&[flag, ""].map(Into::into)).is_err());
            assert!(preview_path(&[flag, "fixture", "--courtyard"].map(Into::into)).is_err());
        }
    }

    #[test]
    fn msaa_is_opt_in_and_combines_with_scene_selection() {
        assert!(matches!(
            options(&[]).unwrap(),
            (scene::Mode::Studio(scene::Daylight::Side), false)
        ));
        for args in [
            ["--msaa", "4", "--light", "a"],
            ["--light", "a", "--msaa", "4"],
        ] {
            assert!(matches!(
                options(&args.map(Into::into)).unwrap(),
                (scene::Mode::Studio(scene::Daylight::Low), true)
            ));
        }
        assert!(matches!(
            options(&["--courtyard", "--msaa", "off"].map(Into::into)).unwrap(),
            (scene::Mode::Courtyard, false)
        ));
        assert!(options(&["--msaa", "2"].map(Into::into)).is_err());
        assert!(options(&["--msaa"].map(Into::into)).is_err());
    }
}
