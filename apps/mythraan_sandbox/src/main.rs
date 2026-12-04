#![forbid(unsafe_code)]

//! Studio editor application.

use std::{ffi::OsStr, process::ExitCode};

use mythraan_app::App;
use mythraan_editor::EditorPlugin;

fn main() -> ExitCode {
    let preview = std::env::args_os().nth(1).as_deref() == Some(OsStr::new("--layout-preview"));
    let result = if preview {
        mythraan_editor::run_layout_preview()
    } else {
        let mut app = App::new();
        app.add_plugin(EditorPlugin);
        mythraan_editor::run(&mut app)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mythraan Editor: {error}");
            ExitCode::FAILURE
        }
    }
}
