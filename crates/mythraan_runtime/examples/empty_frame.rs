#![forbid(unsafe_code)]

//! Opens a window and presents a solid color.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let mut settings = mythraan_runtime::WindowSettings::default();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("--no-vsync") => settings.no_vsync = true,
            Some("--benchmark") => settings.benchmark = true,
            Some("--help" | "-h") => {
                println!("Usage: empty_frame [--no-vsync] [--benchmark]");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("Unknown argument {argument:?}. Use --help for usage.");
                return ExitCode::FAILURE;
            }
        }
    }
    match mythraan_runtime::run(settings) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The empty-frame example requires macOS with a Metal adapter.");
    std::process::ExitCode::FAILURE
}
