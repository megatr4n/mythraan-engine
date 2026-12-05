#![forbid(unsafe_code)]

//! Studio editor application.

use std::{ffi::OsStr, path::Path, process::ExitCode};

use mythraan_app::App;
use mythraan_editor::EditorPlugin;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let result = match args.next().as_deref() {
        Some(flag) if flag == OsStr::new("--layout-preview") => {
            mythraan_editor::run_layout_preview()
        }
        Some(flag) if flag == OsStr::new("--scene-dir") => match (args.next(), args.next()) {
            (Some(directory), None) => run_editor(Some(Path::new(&directory))),
            _ => Err(std::io::Error::other("expected --scene-dir <existing directory>").into()),
        },
        _ => run_editor(None),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mythraan Editor: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_editor(directory: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new();
    app.add_plugin(EditorPlugin);
    match directory {
        Some(directory) => mythraan_editor::run_with_scene_directory(&mut app, directory),
        None => mythraan_editor::run(&mut app),
    }
}
