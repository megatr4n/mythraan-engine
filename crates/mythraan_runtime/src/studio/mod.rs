mod events;
mod glb_preview;
mod props;
mod scene;
mod window;

use crate::StudioOverlay;
use mythraan_core::vfs::DirVfs;
use std::{error::Error, ffi::OsString};

/// Runs the standalone viewer using the walkthrough example's command-line options.
pub fn run_walkthrough(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    if args == ["--help"] {
        println!("Usage: walkthrough [--courtyard | --light a|b] [--msaa off|4]");
        println!("       walkthrough --glb <path-relative-to-current-directory>");
        return Ok(());
    }
    if let Some(path) = preview_path(args)? {
        return run_glb_preview(&DirVfs::new(".")?, path);
    }
    let (mode, msaa4) = options(args)?;
    window::run(mode, msaa4, None)
}

fn preview_path(args: &[OsString]) -> Result<Option<&str>, std::io::Error> {
    if args.first().is_none_or(|arg| arg != "--glb") {
        return Ok(None);
    }
    if let [_, path] = args
        && let Some(path) = path.to_str()
        && !path.is_empty()
    {
        return Ok(Some(path));
    }
    Err(std::io::Error::other("expected --glb <relative GLB path>"))
}

/// Opens a Metal preview of a static GLB at a relative path under the mount.
///
/// # Errors
/// Returns an error if the model cannot be loaded, converted, or rendered.
pub fn run_glb_preview(mount: &DirVfs, path: &str) -> Result<(), Box<dyn Error>> {
    let model = mythraan_assets::load_static_model_glb(mount, path)?;
    window::run(scene::Mode::GlbPreview(model), false, None)
}

pub(crate) fn launch_editor(
    overlay: Box<dyn StudioOverlay>,
    layout_preview: bool,
) -> Result<(), Box<dyn Error>> {
    let mode = if layout_preview {
        scene::Mode::LayoutPreview
    } else {
        scene::Mode::Editor
    };
    window::run(mode, false, Some(overlay))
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
    fn glb_preview_takes_one_utf8_path() {
        assert_eq!(
            preview_path(&["--glb", "models/fixture.glb"].map(Into::into)).unwrap(),
            Some("models/fixture.glb")
        );
        assert_eq!(preview_path(&["--courtyard".into()]).unwrap(), None);
        assert!(preview_path(&["--glb".into()]).is_err());
        assert!(preview_path(&["--glb", ""].map(Into::into)).is_err());
        assert!(preview_path(&["--glb", "fixture.glb", "--courtyard"].map(Into::into)).is_err());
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
