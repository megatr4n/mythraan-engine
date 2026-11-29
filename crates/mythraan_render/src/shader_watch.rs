use std::{io, path::Path, time::Duration};

use mythraan_core::{
    vfs::{DirVfs, Vfs},
    watcher::{FileWatcher, WatchError},
};

const SHADER_FILE: &str = "triangle.wgsl";

pub(crate) struct ShaderWatch {
    files: FileWatcher,
    vfs: DirVfs,
    last_attempt: String,
    initial_read: bool,
}

impl ShaderWatch {
    pub(crate) fn new(directory: &Path, active_source: &str) -> io::Result<Self> {
        Ok(Self {
            files: FileWatcher::watch(directory, Duration::from_millis(60))
                .map_err(io::Error::other)?,
            vfs: DirVfs::new(directory)?,
            last_attempt: active_source.into(),
            initial_read: true,
        })
    }

    pub(crate) fn record_applied(&mut self, source: &str) {
        if source != self.last_attempt {
            source.clone_into(&mut self.last_attempt);
        }
    }

    pub(crate) fn poll(&mut self) -> io::Result<Option<String>> {
        let changed = match self.files.poll() {
            Ok(events) => events
                .iter()
                .any(|event| event.path == Path::new(SHADER_FILE)),
            Err(WatchError::RescanRequired) => true,
            Err(error) => return Err(io::Error::other(error)),
        };
        if !std::mem::take(&mut self.initial_read) && !changed {
            return Ok(None);
        }
        let bytes = self.vfs.read(SHADER_FILE)?;
        let source = String::from_utf8(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if source == self.last_attempt {
            return Ok(None);
        }
        self.last_attempt.clone_from(&source);
        Ok(Some(source))
    }
}
