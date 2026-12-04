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
    use scene::{Daylight, Mode};
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mode = match args.as_slice() {
        [] => Mode::Studio(Daylight::Side),
        [flag] if flag == "--courtyard" => Mode::Courtyard,
        [flag, light] if flag == "--light" && light == "a" => Mode::Studio(Daylight::Low),
        [flag, light] if flag == "--light" && light == "b" => Mode::Studio(Daylight::Side),
        [flag] if flag == "--help" => {
            println!("Usage: walkthrough [--courtyard | --light a|b]");
            return Ok(());
        }
        _ => return Err(std::io::Error::other("expected --courtyard or --light a|b").into()),
    };
    window::run(mode)
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The walkthrough example requires macOS with a Metal adapter.");
    std::process::ExitCode::FAILURE
}
