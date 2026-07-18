use crate::CoreError;
use helm_protocol::Project;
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
}
