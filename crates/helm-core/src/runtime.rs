use crate::adapters::AdapterMsg;
use std::collections::{HashMap, HashSet};
use tokio::sync::{mpsc, Mutex};

/// Live handles for running adapter sessions.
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

    pub(crate) async fn register(&self, session_id: i64, tx: mpsc::UnboundedSender<AdapterMsg>) {
        self.handles.lock().await.insert(session_id, tx);
    }

    pub(crate) async fn sender_for(
        &self,
        session_id: i64,
    ) -> Option<mpsc::UnboundedSender<AdapterMsg>> {
        self.handles.lock().await.get(&session_id).cloned()
    }

    pub(crate) async fn remove(&self, session_id: i64) {
        self.handles.lock().await.remove(&session_id);
        self.interrupted.lock().await.remove(&session_id);
    }

    pub(crate) async fn mark_interrupted(&self, session_id: i64) {
        self.interrupted.lock().await.insert(session_id);
    }

    pub(crate) async fn was_interrupted(&self, session_id: i64) -> bool {
        self.interrupted.lock().await.contains(&session_id)
    }
}
