#![forbid(unsafe_code)]

//! Standalone viewer for the studio and walkable courtyard.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match mythraan_runtime::run_walkthrough(&args) {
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
