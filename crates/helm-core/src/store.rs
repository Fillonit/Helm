use crate::CoreError;
use helm_protocol::{
    AdapterMode, Checkpoint, EventEnvelope, Project, Session, SessionEvent, SessionState,
    UsageSummary, Workspace, WorkspaceStatus,
};
use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS projects (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    repo_path TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    setup_script TEXT
);
CREATE TABLE IF NOT EXISTS workspaces (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id),
    name TEXT NOT NULL,
    branch TEXT NOT NULL,
    worktree_path TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active'
);
CREATE TABLE IF NOT EXISTS sessions (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL REFERENCES workspaces(id),
    agent TEXT NOT NULL,
    adapter TEXT NOT NULL,
    state TEXT NOT NULL,
    resume_token TEXT,
    model TEXT,
    effort TEXT
);
CREATE TABLE IF NOT EXISTS events (
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    seq INTEGER NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (session_id, seq)
);
CREATE TABLE IF NOT EXISTS checkpoints (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL REFERENCES workspaces(id),
    sha TEXT NOT NULL,
    reason TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS usage (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    model TEXT NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cost_usd REAL NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
";

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        let conn = Connection::open(path)?;
        // NOTE: journal_mode returns a row, so execute_batch would error — use pragma_update.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        // Idempotent migration for DBs created before model/effort existed: fresh
        // DBs already have the columns from SCHEMA, existing ones get them here.
        for col in ["model", "effort"] {
            let sql = format!("ALTER TABLE sessions ADD COLUMN {col} TEXT");
            match conn.execute(&sql, []) {
                Ok(_) => {}
                // "duplicate column name" -> column already exists on this DB.
                Err(rusqlite::Error::SqliteFailure(_, Some(msg)))
                    if msg.contains("duplicate column name") => {}
                Err(e) => return Err(CoreError::Db(e)),
            }
        }
        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    pub fn create_project(
        &self,
        name: &str,
        repo_path: &str,
        base_branch: &str,
        setup_script: Option<&str>,
    ) -> Result<Project, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO projects (name, repo_path, base_branch, setup_script) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![name, repo_path, base_branch, setup_script],
        )?;
        let id = conn.last_insert_rowid();
        Ok(Project {
            id,
            name: name.into(),
            repo_path: repo_path.into(),
            base_branch: base_branch.into(),
            setup_script: setup_script.map(Into::into),
        })
    }

    /// Rename / re-configure a project. `repo_path` is immutable (worktrees
    /// derive from it), so only name, base branch, and setup script change.
    pub fn update_project(
        &self,
        id: i64,
        name: &str,
        base_branch: &str,
        setup_script: Option<&str>,
    ) -> Result<Project, CoreError> {
        {
            let conn = self.conn.lock().unwrap();
            let n = conn.execute(
                "UPDATE projects SET name = ?1, base_branch = ?2, setup_script = ?3 WHERE id = ?4",
                rusqlite::params![name, base_branch, setup_script, id],
            )?;
            if n == 0 {
                return Err(CoreError::NotFound(format!("project {id}")));
            }
        }
        self.get_project(id)
    }

    /// Delete a project and every Helm record under it (workspaces, sessions,
    /// events, usage, checkpoints). Children go first because foreign keys are
    /// enforced. The user's real repository and branches are never touched — the
    /// engine removes only Helm-managed worktrees.
    pub fn delete_project(&self, id: i64) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        let ws_of_project = "SELECT id FROM workspaces WHERE project_id = ?1";
        let sess_of_project =
            format!("SELECT id FROM sessions WHERE workspace_id IN ({ws_of_project})");
        conn.execute(
            &format!("DELETE FROM usage WHERE session_id IN ({sess_of_project})"),
            [id],
        )?;
        conn.execute(
            &format!("DELETE FROM events WHERE session_id IN ({sess_of_project})"),
            [id],
        )?;
        conn.execute(
            &format!("DELETE FROM sessions WHERE workspace_id IN ({ws_of_project})"),
            [id],
        )?;
        conn.execute(
            &format!("DELETE FROM checkpoints WHERE workspace_id IN ({ws_of_project})"),
            [id],
        )?;
        conn.execute("DELETE FROM workspaces WHERE project_id = ?1", [id])?;
        conn.execute("DELETE FROM projects WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, repo_path, base_branch, setup_script FROM projects ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], row_to_project)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_project(&self, id: i64) -> Result<Project, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, name, repo_path, base_branch, setup_script FROM projects WHERE id = ?1",
            [id],
            row_to_project,
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("project {id}")),
            other => CoreError::Db(other),
        })
    }

    pub fn create_workspace(
        &self,
        project_id: i64,
        name: &str,
        branch: &str,
        worktree_path: &str,
        base_branch: &str,
    ) -> Result<Workspace, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO workspaces (project_id, name, branch, worktree_path, base_branch, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 'active')",
            rusqlite::params![project_id, name, branch, worktree_path, base_branch],
        )?;
        Ok(Workspace {
            id: conn.last_insert_rowid(),
            project_id,
            name: name.into(),
            branch: branch.into(),
            worktree_path: worktree_path.into(),
            base_branch: base_branch.into(),
            status: WorkspaceStatus::Active,
        })
    }

    pub fn list_workspaces(&self, project_id: i64) -> Result<Vec<Workspace>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, project_id, name, branch, worktree_path, base_branch, status
             FROM workspaces WHERE project_id = ?1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([project_id], row_to_workspace)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_workspace(&self, id: i64) -> Result<Workspace, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, project_id, name, branch, worktree_path, base_branch, status
             FROM workspaces WHERE id = ?1",
            [id],
            row_to_workspace,
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("workspace {id}")),
            other => CoreError::Db(other),
        })
    }

    pub fn set_workspace_status(&self, id: i64, status: WorkspaceStatus) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE workspaces SET status = ?1 WHERE id = ?2",
            rusqlite::params![enum_str(&status), id],
        )?;
        Ok(())
    }

    pub fn create_session(
        &self,
        workspace_id: i64,
        agent: &str,
        adapter: AdapterMode,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Session, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO sessions (workspace_id, agent, adapter, state, model, effort)
             VALUES (?1, ?2, ?3, 'starting', ?4, ?5)",
            rusqlite::params![workspace_id, agent, enum_str(&adapter), model, effort],
        )?;
        Ok(Session {
            id: conn.last_insert_rowid(),
            workspace_id,
            agent: agent.into(),
            adapter,
            state: SessionState::Starting,
            resume_token: None,
            model: model.map(Into::into),
            effort: effort.map(Into::into),
        })
    }

    pub fn get_session(&self, id: i64) -> Result<Session, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, workspace_id, agent, adapter, state, resume_token, model, effort
             FROM sessions WHERE id = ?1",
            [id],
            row_to_session,
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("session {id}")),
            other => CoreError::Db(other),
        })
    }

    pub fn list_sessions(&self, workspace_id: i64) -> Result<Vec<Session>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, workspace_id, agent, adapter, state, resume_token, model, effort
             FROM sessions WHERE workspace_id = ?1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([workspace_id], row_to_session)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_session_state(&self, id: i64, state: SessionState) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET state = ?1 WHERE id = ?2",
            rusqlite::params![enum_str(&state), id],
        )?;
        Ok(())
    }

    pub fn set_session_model_effort(
        &self,
        id: i64,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET model = ?1, effort = ?2 WHERE id = ?3",
            rusqlite::params![model, effort, id],
        )?;
        Ok(())
    }

    /// Permanently remove a session and everything that references it. Children
    /// go first because foreign keys are enforced (`PRAGMA foreign_keys = ON`).
    pub fn delete_session(&self, id: i64) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM usage WHERE session_id = ?1", [id])?;
        conn.execute("DELETE FROM events WHERE session_id = ?1", [id])?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn set_session_resume_token(&self, id: i64, token: &str) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET resume_token = ?1 WHERE id = ?2",
            rusqlite::params![token, id],
        )?;
        Ok(())
    }

    /// Each session's most recent `status` event state, session id ascending.
    /// The UI derives a session's displayed state from the latest status event
    /// in its buffer (not the row), so this is what the daemon reconciles at
    /// startup: any session whose latest status is non-terminal is an orphan
    /// with no live adapter after a restart. Returns only sessions that have at
    /// least one status event.
    pub fn latest_status_by_session(&self) -> Result<Vec<(i64, SessionState)>, CoreError> {
        let conn = self.conn.lock().unwrap();
        // Join each session's highest-seq status event back to its payload. The
        // LIKE filter scopes MAX(seq) to status events, so a later non-status
        // event (e.g. a message) never hides the true latest status.
        let mut stmt = conn.prepare(
            "SELECT e.session_id, e.payload FROM events e \
             JOIN ( \
               SELECT session_id, MAX(seq) AS mseq FROM events \
               WHERE payload LIKE '%\"type\":\"status\"%' \
               GROUP BY session_id \
             ) m ON e.session_id = m.session_id AND e.seq = m.mseq \
             ORDER BY e.session_id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (sid, payload) in rows {
            if let Ok(SessionEvent::Status { state }) =
                serde_json::from_str::<SessionEvent>(&payload)
            {
                out.push((sid, state));
            }
        }
        Ok(out)
    }

    /// Mark a workspace's non-terminal sessions interrupted (used on archive,
    /// when the worktree they run in is being removed).
    pub fn interrupt_workspace_sessions(&self, workspace_id: i64) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET state = 'interrupted' \
             WHERE workspace_id = ?1 AND state NOT IN ('done', 'errored', 'interrupted')",
            [workspace_id],
        )?;
        Ok(())
    }

    pub fn append_event(
        &self,
        session_id: i64,
        event: &SessionEvent,
    ) -> Result<EventEnvelope, CoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE session_id = ?1",
            [session_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO events (session_id, seq, payload) VALUES (?1, ?2, ?3)",
            rusqlite::params![session_id, seq, serde_json::to_string(event).unwrap()],
        )?;
        tx.commit()?;
        Ok(EventEnvelope {
            session_id,
            seq,
            event: event.clone(),
        })
    }

    pub fn events_since(
        &self,
        session_id: i64,
        after_seq: i64,
    ) -> Result<Vec<EventEnvelope>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT seq, payload FROM events WHERE session_id = ?1 AND seq > ?2 ORDER BY seq",
        )?;
        let rows = stmt
            .query_map(rusqlite::params![session_id, after_seq], |row| {
                let seq: i64 = row.get(0)?;
                let payload: String = row.get(1)?;
                Ok((seq, payload))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // Rows are collected above (lock still held), but deserialization happens
        // here: a single malformed payload must be skipped, never `expect`-panic
        // while the conn MutexGuard is held (that would poison the store for the
        // whole daemon).
        Ok(rows
            .into_iter()
            .filter_map(|(seq, payload)| {
                serde_json::from_str(&payload)
                    .ok()
                    .map(|event| EventEnvelope {
                        session_id,
                        seq,
                        event,
                    })
            })
            .collect())
    }

    pub fn create_checkpoint(
        &self,
        workspace_id: i64,
        sha: &str,
        reason: &str,
    ) -> Result<Checkpoint, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO checkpoints (workspace_id, sha, reason) VALUES (?1, ?2, ?3)",
            rusqlite::params![workspace_id, sha, reason],
        )?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT id, workspace_id, sha, reason, created_at FROM checkpoints WHERE id = ?1",
            [id],
            row_to_checkpoint,
        )
        .map_err(CoreError::Db)
    }

    pub fn list_checkpoints(&self, workspace_id: i64) -> Result<Vec<Checkpoint>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, workspace_id, sha, reason, created_at FROM checkpoints
             WHERE workspace_id = ?1 ORDER BY id DESC",
        )?;
        let rows = stmt
            .query_map([workspace_id], row_to_checkpoint)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_checkpoint(&self, id: i64) -> Result<Checkpoint, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, workspace_id, sha, reason, created_at FROM checkpoints WHERE id = ?1",
            [id],
            row_to_checkpoint,
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("checkpoint {id}")),
            other => CoreError::Db(other),
        })
    }

    pub fn insert_usage(
        &self,
        session_id: i64,
        model: &str,
        input_tokens: i64,
        output_tokens: i64,
        cost_usd: f64,
    ) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO usage (session_id, model, input_tokens, output_tokens, cost_usd)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![session_id, model, input_tokens, output_tokens, cost_usd],
        )?;
        Ok(())
    }

    pub fn usage_summary(&self, workspace_id: Option<i64>) -> Result<UsageSummary, CoreError> {
        let conn = self.conn.lock().unwrap();
        let map = |row: &rusqlite::Row<'_>| {
            Ok(UsageSummary {
                input_tokens: row.get::<_, Option<i64>>(0)?.unwrap_or(0),
                output_tokens: row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                cost_usd: row.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
            })
        };
        let summary = match workspace_id {
            Some(wid) => conn.query_row(
                "SELECT SUM(u.input_tokens), SUM(u.output_tokens), SUM(u.cost_usd)
                 FROM usage u JOIN sessions s ON s.id = u.session_id
                 WHERE s.workspace_id = ?1",
                [wid],
                map,
            )?,
            None => conn.query_row(
                "SELECT SUM(input_tokens), SUM(output_tokens), SUM(cost_usd) FROM usage",
                [],
                map,
            )?,
        };
        Ok(summary)
    }
}

fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

fn enum_from_str<T: serde::de::DeserializeOwned>(s: &str) -> T {
    serde_json::from_value(serde_json::Value::String(s.to_string())).unwrap()
}

fn row_to_workspace(row: &rusqlite::Row<'_>) -> rusqlite::Result<Workspace> {
    Ok(Workspace {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        branch: row.get(3)?,
        worktree_path: row.get(4)?,
        base_branch: row.get(5)?,
        status: enum_from_str(&row.get::<_, String>(6)?),
    })
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        agent: row.get(2)?,
        adapter: enum_from_str(&row.get::<_, String>(3)?),
        state: enum_from_str(&row.get::<_, String>(4)?),
        resume_token: row.get(5)?,
        model: row.get(6)?,
        effort: row.get(7)?,
    })
}

fn row_to_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        repo_path: row.get(2)?,
        base_branch: row.get(3)?,
        setup_script: row.get(4)?,
    })
}

fn row_to_checkpoint(row: &rusqlite::Row<'_>) -> rusqlite::Result<Checkpoint> {
    Ok(Checkpoint {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        sha: row.get(2)?,
        reason: row.get(3)?,
        created_at: row.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("helm.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn create_and_list_projects() {
        let (_dir, store) = temp_store();
        let p = store
            .create_project("helm", "/tmp/helm", "main", None)
            .unwrap();
        assert_eq!(p.name, "helm");
        assert!(p.id > 0);
        let all = store.list_projects().unwrap();
        assert_eq!(all, vec![p]);
    }

    #[test]
    fn get_missing_project_is_not_found() {
        let (_dir, store) = temp_store();
        assert!(matches!(
            store.get_project(999),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn reopening_preserves_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("helm.db");
        Store::open(&path)
            .unwrap()
            .create_project("a", "/r", "main", Some("make setup"))
            .unwrap();
        let p = &Store::open(&path).unwrap().list_projects().unwrap()[0];
        assert_eq!(p.setup_script.as_deref(), Some("make setup"));
    }

    use helm_protocol::{AdapterMode, SessionState, WorkspaceStatus};

    fn seeded(store: &Store) -> i64 {
        store.create_project("p", "/r", "main", None).unwrap().id
    }

    #[test]
    fn latest_status_by_session_reports_most_recent_status_per_session() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store
            .create_workspace(pid, "a", "helm/a", "/wt/a", "main")
            .unwrap();
        let live = store
            .create_session(w.id, "claude", AdapterMode::Structured, None, None)
            .unwrap();
        let ended = store
            .create_session(w.id, "codex", AdapterMode::Structured, None, None)
            .unwrap();
        // No status event at all — must be absent from the result.
        let silent = store
            .create_session(w.id, "shell", AdapterMode::Pty, None, None)
            .unwrap();

        let status = |state| SessionEvent::Status { state };
        // `live` ends on a non-terminal status; a later non-status event must
        // not hide it.
        store
            .append_event(live.id, &status(SessionState::Running))
            .unwrap();
        store
            .append_event(live.id, &status(SessionState::WaitingForInput))
            .unwrap();
        store
            .append_event(
                live.id,
                &SessionEvent::Message {
                    role: "user".into(),
                    text: "hi".into(),
                },
            )
            .unwrap();
        // `ended` ends on a terminal status.
        store
            .append_event(ended.id, &status(SessionState::Running))
            .unwrap();
        store
            .append_event(ended.id, &status(SessionState::Done))
            .unwrap();
        let _ = silent;

        assert_eq!(
            store.latest_status_by_session().unwrap(),
            vec![
                (live.id, SessionState::WaitingForInput),
                (ended.id, SessionState::Done),
            ]
        );
    }

    #[test]
    fn workspace_lifecycle() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store
            .create_workspace(pid, "feat-x", "helm/feat-x", "/wt/feat-x", "main")
            .unwrap();
        assert_eq!(w.status, WorkspaceStatus::Active);
        store
            .set_workspace_status(w.id, WorkspaceStatus::Archived)
            .unwrap();
        assert_eq!(
            store.get_workspace(w.id).unwrap().status,
            WorkspaceStatus::Archived
        );
        assert_eq!(store.list_workspaces(pid).unwrap().len(), 1);
    }

    #[test]
    fn session_lifecycle() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s = store
            .create_session(w.id, "claude-code", AdapterMode::Structured, None, None)
            .unwrap();
        assert_eq!(s.state, SessionState::Starting);
        store
            .set_session_state(s.id, SessionState::Running)
            .unwrap();
        store.set_session_resume_token(s.id, "sess-abc123").unwrap();
        let got = &store.list_sessions(w.id).unwrap()[0];
        assert_eq!(got.state, SessionState::Running);
        assert_eq!(got.resume_token.as_deref(), Some("sess-abc123"));
    }

    use helm_protocol::SessionEvent;

    #[test]
    fn events_get_sequential_seq_per_session() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s1 = store
            .create_session(w.id, "claude-code", AdapterMode::Structured, None, None)
            .unwrap();
        let s2 = store
            .create_session(w.id, "codex", AdapterMode::Structured, None, None)
            .unwrap();

        let e1 = store
            .append_event(
                s1.id,
                &SessionEvent::Status {
                    state: SessionState::Running,
                },
            )
            .unwrap();
        let e2 = store
            .append_event(
                s1.id,
                &SessionEvent::Message {
                    role: "user".into(),
                    text: "go".into(),
                },
            )
            .unwrap();
        let other = store
            .append_event(
                s2.id,
                &SessionEvent::Status {
                    state: SessionState::Running,
                },
            )
            .unwrap();

        assert_eq!((e1.seq, e2.seq, other.seq), (1, 2, 1));
    }

    #[test]
    fn events_since_filters_and_orders() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s = store
            .create_session(w.id, "claude-code", AdapterMode::Structured, None, None)
            .unwrap();
        for i in 0..5 {
            store
                .append_event(
                    s.id,
                    &SessionEvent::Message {
                        role: "assistant".into(),
                        text: format!("m{i}"),
                    },
                )
                .unwrap();
        }
        let tail = store.events_since(s.id, 3).unwrap();
        assert_eq!(tail.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![4, 5]);
        assert_eq!(store.events_since(s.id, 0).unwrap().len(), 5);
    }

    #[test]
    fn events_since_skips_malformed_payload_without_panicking() {
        // A malformed payload row (e.g. a schema change or a manual write) must
        // not panic while the conn lock is held — that would poison the store.
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("helm.db");
        let store = Store::open(&db_path).unwrap();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s = store
            .create_session(w.id, "codex", AdapterMode::Structured, None, None)
            .unwrap();

        // Inject a garbage payload at seq 1 via a second connection to the same
        // db file (the daemon's connection stays untouched).
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "INSERT INTO events (session_id, seq, payload) VALUES (?1, 1, 'not json')",
            [s.id],
        )
        .unwrap();
        drop(raw);

        // A valid event appended through the store gets seq 2.
        let valid = store
            .append_event(
                s.id,
                &SessionEvent::Message {
                    role: "assistant".into(),
                    text: "hello".into(),
                },
            )
            .unwrap();
        assert_eq!(valid.seq, 2);

        // events_since returns only the valid event and does not panic.
        let events = store.events_since(s.id, 0).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0], valid);

        // The store is not poisoned: a subsequent call still works.
        assert_eq!(store.list_sessions(w.id).unwrap().len(), 1);
    }

    #[test]
    fn checkpoint_crud() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let c1 = store
            .create_checkpoint(w.id, "abc123", "before turn 1")
            .unwrap();
        let _c2 = store
            .create_checkpoint(w.id, "def456", "before turn 2")
            .unwrap();
        assert!(c1.id > 0);
        let list = store.list_checkpoints(w.id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].sha, "def456", "newest first");
        assert_eq!(store.get_checkpoint(c1.id).unwrap().reason, "before turn 1");
        assert!(matches!(
            store.get_checkpoint(9999),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn usage_summary_scopes_by_workspace() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w1 = store
            .create_workspace(pid, "a", "b1", "/c1", "main")
            .unwrap();
        let w2 = store
            .create_workspace(pid, "b", "b2", "/c2", "main")
            .unwrap();
        let s1 = store
            .create_session(w1.id, "claude", AdapterMode::Structured, None, None)
            .unwrap();
        let s2 = store
            .create_session(w2.id, "codex", AdapterMode::Structured, None, None)
            .unwrap();
        store
            .insert_usage(s1.id, "claude-fable-5", 100, 50, 0.10)
            .unwrap();
        store
            .insert_usage(s1.id, "claude-fable-5", 200, 60, 0.20)
            .unwrap();
        store.insert_usage(s2.id, "gpt-5", 400, 70, 0.40).unwrap();

        let w1_sum = store.usage_summary(Some(w1.id)).unwrap();
        assert_eq!((w1_sum.input_tokens, w1_sum.output_tokens), (300, 110));
        assert!((w1_sum.cost_usd - 0.30).abs() < 1e-9);

        let all = store.usage_summary(None).unwrap();
        assert_eq!(all.input_tokens, 700);
    }

    #[test]
    fn session_carries_model_and_effort() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store
            .create_workspace(pid, "a", "helm/a", "/wt/a", "main")
            .unwrap();
        let s = store
            .create_session(
                w.id,
                "claude",
                AdapterMode::Structured,
                Some("opus"),
                Some("high"),
            )
            .unwrap();
        assert_eq!(s.model.as_deref(), Some("opus"));
        assert_eq!(s.effort.as_deref(), Some("high"));

        store
            .set_session_model_effort(s.id, Some("sonnet"), Some("low"))
            .unwrap();
        let got = store.get_session(s.id).unwrap();
        assert_eq!(got.model.as_deref(), Some("sonnet"));
        assert_eq!(got.effort.as_deref(), Some("low"));

        // null clears back to the agent default
        store.set_session_model_effort(s.id, None, None).unwrap();
        let cleared = store.get_session(s.id).unwrap();
        assert_eq!(cleared.model, None);
        assert_eq!(cleared.effort, None);
    }

    #[test]
    fn usage_summary_empty_is_zero() {
        let (_dir, store) = temp_store();
        let sum = store.usage_summary(None).unwrap();
        assert_eq!(
            (sum.input_tokens, sum.output_tokens, sum.cost_usd),
            (0, 0, 0.0)
        );
    }
}
