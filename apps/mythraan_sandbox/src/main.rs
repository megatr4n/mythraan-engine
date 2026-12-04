#![forbid(unsafe_code)]

//! Studio editor application.

use std::process::ExitCode;

use mythraan_app::App;
use mythraan_editor::EditorPlugin;

fn main() -> ExitCode {
    let mut app = App::new();
    app.add_plugin(EditorPlugin);
    match mythraan_editor::run(&mut app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mythraan Editor: {error}");
            ExitCode::FAILURE
        }
    }
}
