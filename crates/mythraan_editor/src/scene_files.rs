use std::sync::Arc;

use mythraan_core::vfs::DirVfs;
use mythraan_runtime::{StudioSceneError, StudioSceneRequest, StudioSceneResponse};
use mythraan_scene::SceneDocument;

enum Leave {
    Open(String),
    Close,
}

enum Dialog {
    Open,
    ImportGlb,
    ImportTextured,
    Save(Option<Leave>),
    Unsaved(Leave),
    Error(String),
}

enum Operation {
    Open(String),
    Save(String, Option<Leave>),
}

#[derive(PartialEq, Eq)]
enum Choice {
    Wait,
    Confirm,
    Cancel,
    Save,
    Discard,
}

#[derive(Default)]
pub(crate) struct SceneFiles {
    pub(crate) demo_only: bool,
    pub(crate) mount: Option<Arc<DirVfs>>,
    pub(crate) import: Option<(Arc<DirVfs>, String)>,
    pub(crate) textured_import: Option<(Arc<DirVfs>, String)>,
    pub(crate) close_requested: bool,
    pub(crate) close: bool,
    path: Option<String>,
    pending: Option<(Option<StudioSceneRequest>, Operation)>,
    dialog: Option<Dialog>,
    filename: String,
    focus_filename: bool,
}

impl SceneFiles {
    pub(crate) fn busy(&self) -> bool {
        self.dialog.is_some()
            || self.pending.is_some()
            || self.import.is_some()
            || self.textured_import.is_some()
    }

    pub(crate) fn menu(&mut self, ui: &mut egui::Ui, allow: bool) {
        ui.add_enabled_ui(allow && !self.demo_only && !self.busy(), |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Open Scene…").clicked() {
                    self.ask_path(Dialog::Open);
                    ui.close();
                }
                if ui.button("Import GLB…").clicked() {
                    self.ask_path(Dialog::ImportGlb);
                    ui.close();
                }
                if ui.button("Import Textured glTF…").clicked() {
                    self.ask_path(Dialog::ImportTextured);
                    ui.close();
                }
                if ui.button("Save Scene").clicked() {
                    self.save(None);
                    ui.close();
                }
                if ui.button("Save Scene As…").clicked() {
                    self.ask_path(Dialog::Save(None));
                    ui.close();
                }
                if ui.button("Close Window").clicked() {
                    self.close_requested = true;
                    ui.close();
                }
                if let Some(path) = &self.path {
                    ui.separator();
                    ui.add(egui::Label::new(path).wrap());
                }
            });
        });
    }

    pub(crate) fn show_dialog(&mut self, ctx: &egui::Context, dirty: bool) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let modal =
            egui::Modal::new(egui::Id::unique("scene files")).show(ctx, |ui| match &dialog {
                Dialog::Open | Dialog::Save(_) | Dialog::ImportGlb | Dialog::ImportTextured => {
                    let (action, title, prompt) = match dialog {
                        Dialog::Open => (
                            "Open",
                            "Open Scene",
                            "Enter a .scene.ron path relative to the scene directory.",
                        ),
                        Dialog::Save(_) => (
                            "Save",
                            "Save Scene",
                            "Enter a .scene.ron path relative to the scene directory.",
                        ),
                        Dialog::ImportTextured => (
                            "Import",
                            "Import Textured glTF",
                            "Enter a .gltf path relative to the scene directory.",
                        ),
                        _ => (
                            "Import",
                            "Import GLB",
                            "Enter a .glb path relative to the scene directory.",
                        ),
                    };
                    ui.heading(title);
                    ui.label(prompt);
                    let entry = ui.text_edit_singleline(&mut self.filename);
                    if std::mem::take(&mut self.focus_filename) {
                        entry.request_focus();
                    }
                    let valid = !self.filename.trim().is_empty();
                    let submit = ui.add_enabled(valid, egui::Button::new(action)).clicked();
                    if valid
                        && (submit
                            || entry.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                    {
                        Choice::Confirm
                    } else if ui.button("Cancel").clicked() {
                        Choice::Cancel
                    } else {
                        Choice::Wait
                    }
                }
                Dialog::Unsaved(_) => {
                    ui.heading("Unsaved changes");
                    ui.label("Save the current scene before continuing?");
                    ui.horizontal(|ui| {
                        for (label, choice) in [
                            ("Save", Choice::Save),
                            ("Discard", Choice::Discard),
                            ("Cancel", Choice::Cancel),
                        ] {
                            if ui.button(label).clicked() {
                                return choice;
                            }
                        }
                        Choice::Wait
                    })
                    .inner
                }
                Dialog::Error(message) => {
                    ui.heading("Scene file error");
                    ui.label(message.as_str());
                    if ui.button("OK").clicked() {
                        Choice::Cancel
                    } else {
                        Choice::Wait
                    }
                }
            });
        let choice = if modal.should_close() {
            Choice::Cancel
        } else {
            modal.inner
        };
        self.choose(dialog, choice, dirty);
    }

    fn choose(&mut self, dialog: Dialog, choice: Choice, dirty: bool) {
        match (dialog, choice) {
            (dialog, Choice::Wait) => self.dialog = Some(dialog),
            (Dialog::Open, Choice::Confirm) => {
                self.leave(Leave::Open(self.filename.trim().to_owned()), dirty)
            }
            (Dialog::Save(then), Choice::Confirm) => {
                self.queue_save(self.filename.trim().to_owned(), then)
            }
            (kind @ (Dialog::ImportGlb | Dialog::ImportTextured), Choice::Confirm) => {
                if let Some(mount) = &self.mount {
                    let request = Some((Arc::clone(mount), self.filename.trim().to_owned()));
                    if matches!(kind, Dialog::ImportTextured) {
                        self.textured_import = request;
                    } else {
                        self.import = request;
                    }
                } else {
                    self.show_error("The scene directory is unavailable.".to_owned());
                }
            }
            (Dialog::Unsaved(leave), Choice::Save) => self.save(Some(leave)),
            (Dialog::Unsaved(leave), Choice::Discard) => self.proceed(leave),
            _ => {}
        }
    }

    fn ask_path(&mut self, dialog: Dialog) {
        if self.demo_only {
            return;
        }
        self.filename = if matches!(dialog, Dialog::ImportGlb | Dialog::ImportTextured) {
            String::new()
        } else {
            self.path.clone().unwrap_or_default()
        };
        self.focus_filename = true;
        self.dialog = Some(dialog);
    }

    pub(crate) fn handle_close(&mut self, dirty: bool) {
        self.dialog = None;
        self.leave(Leave::Close, dirty && !self.demo_only);
    }

    fn leave(&mut self, leave: Leave, dirty: bool) {
        if dirty {
            self.dialog = Some(Dialog::Unsaved(leave));
        } else {
            self.proceed(leave);
        }
    }

    fn proceed(&mut self, leave: Leave) {
        match leave {
            Leave::Close => self.close = true,
            Leave::Open(path) => {
                if let Err(error) = self.open(path) {
                    self.dialog = Some(Dialog::Error(error));
                }
            }
        }
    }

    pub(crate) fn open(&mut self, path: String) -> Result<(), String> {
        let document = SceneDocument::load(self.mounted()?, &path)
            .map_err(|error| format!("{path}: {error}"))?;
        self.pending = Some((
            Some(StudioSceneRequest::Replace(document)),
            Operation::Open(path),
        ));
        Ok(())
    }

    fn save(&mut self, then: Option<Leave>) {
        if self.demo_only {
            return;
        }
        if let Some(path) = self.path.clone() {
            self.queue_save(path, then);
        } else {
            self.ask_path(Dialog::Save(then));
        }
    }

    fn queue_save(&mut self, path: String, then: Option<Leave>) {
        self.pending = Some((
            Some(StudioSceneRequest::Snapshot),
            Operation::Save(path, then),
        ));
    }

    pub(crate) fn take_request(&mut self, editing: bool) -> Option<StudioSceneRequest> {
        if !editing {
            return None;
        }
        self.pending.as_mut()?.0.take()
    }

    pub(crate) fn asset_open_failed(&mut self, error: &str) {
        let message = match self.pending.take() {
            Some((_, Operation::Open(path))) => format!("{path}: {error}"),
            _ => error.to_owned(),
        };
        self.show_error(message);
    }

    /// Returns true after a save or a scene replacement succeeds.
    pub(crate) fn complete(
        &mut self,
        response: Result<StudioSceneResponse, StudioSceneError>,
    ) -> bool {
        let Some((_, operation)) = self.pending.take() else {
            return false;
        };
        match (response, operation) {
            (Ok(StudioSceneResponse::Replaced), Operation::Open(path)) => {
                self.path = Some(path);
                return true;
            }
            (Ok(StudioSceneResponse::Snapshot(document)), Operation::Save(path, then)) => {
                match self.mounted().and_then(|mount| {
                    document
                        .save(mount, &path)
                        .map_err(|error| error.to_string())
                }) {
                    Ok(()) => {
                        self.path = Some(path);
                        if let Some(leave) = then {
                            self.proceed(leave);
                        }
                        return true;
                    }
                    Err(error) => self.dialog = Some(Dialog::Error(error)),
                }
            }
            (Err(error), Operation::Open(path) | Operation::Save(path, _)) => {
                self.dialog = Some(Dialog::Error(format!("{path}: {error}")));
            }
            _ => self.dialog = Some(Dialog::Error("Unexpected scene response".to_owned())),
        }
        false
    }

    fn mounted(&self) -> Result<&DirVfs, String> {
        self.mount
            .as_deref()
            .ok_or_else(|| "The scene directory is unavailable.".to_owned())
    }

    pub(crate) fn show_error(&mut self, error: String) {
        self.dialog = Some(Dialog::Error(error));
    }
}

#[cfg(test)]
mod tests;
