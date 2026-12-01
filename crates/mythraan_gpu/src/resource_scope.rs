use std::sync::{Arc, Mutex};

pub(crate) struct DropQueue<T>(Arc<Mutex<Vec<Vec<T>>>>);

impl<T> Default for DropQueue<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T> DropQueue<T> {
    pub(crate) fn scope(&self) -> Scope<T> {
        Scope {
            queue: Arc::clone(&self.0),
            resources: Vec::new(),
        }
    }

    pub(crate) fn take(&self) -> Vec<Vec<T>> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|error| error.into_inner()))
    }

    pub(crate) fn owns(&self, scope: &Scope<T>) -> bool {
        Arc::ptr_eq(&self.0, &scope.queue)
    }
}

pub(crate) struct Scope<T> {
    queue: Arc<Mutex<Vec<Vec<T>>>>,
    resources: Vec<T>,
}

impl<T> Scope<T> {
    pub(crate) fn track(&mut self, resource: T) {
        self.resources.push(resource);
    }
}

impl<T> Drop for Scope<T> {
    fn drop(&mut self) {
        if !self.resources.is_empty() {
            self.queue
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(std::mem::take(&mut self.resources));
        }
    }
}
