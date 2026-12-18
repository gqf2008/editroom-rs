//! Shared handle the views read the backend through.

use std::sync::{Arc, Mutex};

use crate::backend::Backend;
use crate::view_model::WorkspaceView;

/// Shared handle the views read through. Stage A draws whatever `snapshot()`
/// returns each frame; editing calls land on the same lock.
#[derive(Clone)]
pub struct BackendHandle(Arc<Mutex<Box<dyn Backend>>>);

impl BackendHandle {
    pub fn new(backend: Box<dyn Backend>) -> Self {
        Self(Arc::new(Mutex::new(backend)))
    }

    /// Pull everything the window draws this frame.
    pub fn snapshot(&self) -> WorkspaceView {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot()
    }

    /// Stop background workers (called before the capture path exits).
    #[cfg_attr(not(feature = "evidence"), allow(dead_code))]
    pub fn shutdown(&self) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .shutdown();
    }

    /// Run one edit against the backend (Stage B's commands go through here).
    #[allow(dead_code)]
    pub fn with<R>(&self, f: impl FnOnce(&mut dyn Backend) -> R) -> R {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut **guard)
    }
}
