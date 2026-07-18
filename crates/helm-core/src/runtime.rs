use crate::adapters::AdapterMsg;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use tokio::sync::mpsc;

/// Live handles for running adapter sessions.
///
/// Every operation is a short, non-await lock hold, so plain `std::sync::Mutex`
/// is used — this lets the PTY pump's sync `on_exit` closure clean up without
/// needing an async context.
pub(crate) struct Runtime {
    handles: Mutex<HashMap<i64, mpsc::UnboundedSender<AdapterMsg>>>,
    interrupted: Mutex<HashSet<i64>>,
}

impl Runtime {
    pub(crate) fn new() -> Self {
        Runtime {
            handles: Mutex::new(HashMap::new()),
            interrupted: Mutex::new(HashSet::new()),
        }
    }

    pub(crate) fn register(&self, session_id: i64, tx: mpsc::UnboundedSender<AdapterMsg>) {
        self.handles.lock().unwrap().insert(session_id, tx);
    }

    pub(crate) fn sender_for(&self, session_id: i64) -> Option<mpsc::UnboundedSender<AdapterMsg>> {
        self.handles.lock().unwrap().get(&session_id).cloned()
    }

    pub(crate) fn remove(&self, session_id: i64) {
        self.handles.lock().unwrap().remove(&session_id);
        self.interrupted.lock().unwrap().remove(&session_id);
    }

    pub(crate) fn mark_interrupted(&self, session_id: i64) {
        self.interrupted.lock().unwrap().insert(session_id);
    }

    pub(crate) fn was_interrupted(&self, session_id: i64) -> bool {
        self.interrupted.lock().unwrap().contains(&session_id)
    }
}
