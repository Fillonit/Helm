use crate::CoreError;
use helm_protocol::{AdapterMode, Project, Session, SessionState, Workspace, WorkspaceStatus};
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
    resume_token TEXT
);
CREATE TABLE IF NOT EXISTS events (
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    seq INTEGER NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (session_id, seq)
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
    ) -> Result<Session, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO sessions (workspace_id, agent, adapter, state) VALUES (?1, ?2, ?3, 'starting')",
            rusqlite::params![workspace_id, agent, enum_str(&adapter)],
        )?;
        Ok(Session {
            id: conn.last_insert_rowid(),
            workspace_id,
            agent: agent.into(),
            adapter,
            state: SessionState::Starting,
            resume_token: None,
        })
    }

    pub fn list_sessions(&self, workspace_id: i64) -> Result<Vec<Session>, CoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, workspace_id, agent, adapter, state, resume_token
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

    pub fn set_session_resume_token(&self, id: i64, token: &str) -> Result<(), CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET resume_token = ?1 WHERE id = ?2",
            rusqlite::params![token, id],
        )?;
        Ok(())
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
            .create_session(w.id, "claude-code", AdapterMode::Structured)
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
}
