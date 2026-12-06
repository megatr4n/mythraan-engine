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
        return Ok(());
    }
    let (mode, msaa4) = options(args)?;
    window::run(mode, msaa4, None)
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
