#![forbid(unsafe_code)]

//! A walkable courtyard rendered with the existing instanced scene and shadow passes.

#[cfg(target_os = "macos")]
mod scene;

#[cfg(target_os = "macos")]
mod window;

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    match window::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Walkthrough: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The walkthrough example requires macOS with a Metal adapter.");
    std::process::ExitCode::FAILURE
}
