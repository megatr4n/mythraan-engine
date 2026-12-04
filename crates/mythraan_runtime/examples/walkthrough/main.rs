#![forbid(unsafe_code)]

//! A calm editor scene and a walkable courtyard using the instanced renderer.

#[cfg(target_os = "macos")]
mod scene;

#[cfg(target_os = "macos")]
mod window;

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    match launch() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Walkthrough: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(target_os = "macos")]
fn launch() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.as_slice() == ["--help"] {
        println!("Usage: walkthrough [--courtyard | --light a|b] [--msaa off|4]");
        return Ok(());
    }
    let (mode, msaa4) = options(&args)?;
    window::run(mode, msaa4)
}

#[cfg(target_os = "macos")]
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

#[cfg(all(test, target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The walkthrough example requires macOS with a Metal adapter.");
    std::process::ExitCode::FAILURE
}
