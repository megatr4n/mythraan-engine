#![forbid(unsafe_code)]

//! Opens a window and presents a solid color or a verification triangle.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let mut settings = mythraan_runtime::WindowSettings::default();
    let mut measurements = mythraan_runtime::MeasurementOptions::default();
    let mut triangle = false;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--triangle") => triangle = true,
            Some("--no-vsync") => settings.no_vsync = true,
            Some("--benchmark") => settings.benchmark = true,
            Some("--gpu-timing") => measurements.gpu_completion = true,
            Some("--trace") => {
                let Some(path) = arguments.next() else {
                    eprintln!("--trace requires a file path");
                    return ExitCode::FAILURE;
                };
                measurements.trace = Some(path.into());
            }
            Some("--help" | "-h") => {
                println!(
                    "Usage: empty_frame [--triangle] [--no-vsync] [--benchmark [--trace PATH] [--gpu-timing]]"
                );
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("Unknown argument {argument:?}. Use --help for usage.");
                return ExitCode::FAILURE;
            }
        }
    }
    let result = if triangle {
        mythraan_runtime::run_triangle(settings, measurements)
    } else {
        mythraan_runtime::run_measured(settings, measurements)
    };
    match result {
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
