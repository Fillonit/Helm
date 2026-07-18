# Helm Phase 1 — Engine Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Helm's persistent engine: a Rust daemon (`helmd`) that manages projects, git-worktree workspaces, and sessions, persists an append-only event log in SQLite, and serves clients over newline-delimited JSON on a Unix socket.

**Architecture:** Cargo workspace with three crates. `helm-protocol` defines every shared type (domain models, session events, RPC envelopes) — it is the contract all future clients (Tauri app, CLI, mobile) compile against. `helm-core` implements the engine: SQLite store, broadcast event bus, worktree manager (shells out to `git`), and an `Engine` facade that composes them. `helmd` wraps `Engine` in a Unix-socket ndjson-RPC server. No UI in this plan — the deliverable is a daemon you can drive with `nc`.

**Tech Stack:** Rust (edition 2021), tokio, serde/serde_json, rusqlite (bundled), thiserror/anyhow, tempfile (tests). Git operations shell out to the `git` binary (worktree support in libgit2 is poor; every competitor shells out too).

## Global Constraints

- macOS is the only target platform for Phase 1. Unix-only APIs (`UnixListener`) are fine.
- Rust edition **2021**. Dependencies: `tokio = { version = "1", features = ["full"] }`, `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `rusqlite = { version = "0.31", features = ["bundled"] }`, `thiserror = "1"`, `anyhow = "1"` (binaries only), `dirs = "5"`, dev-dep `tempfile = "3"`.
- Commit style: Conventional Commits, imperative, subject < 72 chars. Repo git config already sets author (Fillonit Ibishi <contact@fillonit.tech>) — plain `git commit` is correct; never add an AI author.
- All tests must be deterministic: temp dirs via `tempfile`, no network, no global state. Worktree tests create their own throwaway git repos.
- Wire format: **one JSON object per line** (ndjson) both directions. No length prefixes.
- The daemon must never panic on malformed client input — return an RPC error instead.
- Run `cargo fmt` before every commit; `cargo clippy --workspace` must be warning-clean at the end of each task.

---

### Task 1: Cargo workspace scaffold

**Files:**
- Create: `Cargo.toml` (workspace root)
- Create: `crates/helm-protocol/Cargo.toml`, `crates/helm-protocol/src/lib.rs`
- Create: `crates/helm-core/Cargo.toml`, `crates/helm-core/src/lib.rs`
- Create: `crates/helmd/Cargo.toml`, `crates/helmd/src/main.rs`

**Interfaces:**
- Consumes: nothing (first task).
- Produces: a building workspace; crate names `helm-protocol`, `helm-core`, `helmd` used by every later task.

- [ ] **Step 1: Create the workspace manifest**

`Cargo.toml`:
```toml
[workspace]
resolver = "2"
members = ["crates/helm-protocol", "crates/helm-core", "crates/helmd"]

[workspace.package]
version = "0.1.0"
edition = "2021"

[workspace.dependencies]
tokio = { version = "1", features = ["full"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
rusqlite = { version = "0.31", features = ["bundled"] }
thiserror = "1"
anyhow = "1"
dirs = "5"
tempfile = "3"
```

- [ ] **Step 2: Create the three crates**

`crates/helm-protocol/Cargo.toml`:
```toml
[package]
name = "helm-protocol"
version.workspace = true
edition.workspace = true

[dependencies]
serde.workspace = true
serde_json.workspace = true
```

`crates/helm-protocol/src/lib.rs`:
```rust
//! Shared types: domain models, session events, RPC envelopes.
```

`crates/helm-core/Cargo.toml`:
```toml
[package]
name = "helm-core"
version.workspace = true
edition.workspace = true

[dependencies]
helm-protocol = { path = "../helm-protocol" }
tokio.workspace = true
serde.workspace = true
serde_json.workspace = true
rusqlite.workspace = true
thiserror.workspace = true

[dev-dependencies]
tempfile.workspace = true
```

`crates/helm-core/src/lib.rs`:
```rust
//! Helm engine: store, event bus, worktree manager, engine facade.
```

`crates/helmd/Cargo.toml`:
```toml
[package]
name = "helmd"
version.workspace = true
edition.workspace = true

[dependencies]
helm-protocol = { path = "../helm-protocol" }
helm-core = { path = "../helm-core" }
tokio.workspace = true
serde_json.workspace = true
anyhow.workspace = true
dirs.workspace = true

[dev-dependencies]
tempfile.workspace = true
```

`crates/helmd/src/main.rs`:
```rust
fn main() {
    println!("helmd {}", env!("CARGO_PKG_VERSION"));
}
```

- [ ] **Step 3: Verify it builds and runs**

Run: `cargo build --workspace && cargo run -p helmd`
Expected: builds cleanly, prints `helmd 0.1.0`

- [ ] **Step 4: Commit**

```bash
git add Cargo.toml Cargo.lock crates/
git commit -m "chore: scaffold cargo workspace with protocol, core, daemon crates"
```

---

### Task 2: Domain types in helm-protocol

**Files:**
- Create: `crates/helm-protocol/src/domain.rs`
- Modify: `crates/helm-protocol/src/lib.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `Project`, `Workspace`, `WorkspaceStatus`, `Session`, `SessionState`, `AdapterMode` — exact shapes below; the store (Task 4-6) and RPC layer (Task 11) depend on them.

- [ ] **Step 1: Write failing round-trip tests**

Append to `crates/helm-protocol/src/lib.rs`:
```rust
pub mod domain;
pub use domain::*;
```

`crates/helm-protocol/src/domain.rs` (tests first — types referenced don't exist yet):
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_round_trips_through_json() {
        let p = Project {
            id: 1,
            name: "helm".into(),
            repo_path: "/tmp/helm".into(),
            base_branch: "main".into(),
            setup_script: Some("npm install".into()),
        };
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn session_state_serializes_snake_case() {
        let json = serde_json::to_string(&SessionState::WaitingForInput).unwrap();
        assert_eq!(json, "\"waiting_for_input\"");
    }

    #[test]
    fn adapter_mode_serializes_snake_case() {
        assert_eq!(serde_json::to_string(&AdapterMode::Pty).unwrap(), "\"pty\"");
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-protocol`
Expected: FAIL to compile — `Project`, `SessionState`, `AdapterMode` not defined.

- [ ] **Step 3: Implement the domain types**

Prepend to `crates/helm-protocol/src/domain.rs`:
```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub repo_path: String,
    pub base_branch: String,
    pub setup_script: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceStatus {
    Active,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub branch: String,
    pub worktree_path: String,
    pub base_branch: String,
    pub status: WorkspaceStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterMode {
    Structured,
    Pty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Starting,
    Running,
    WaitingForInput,
    NeedsReview,
    Errored,
    Interrupted,
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: i64,
    pub workspace_id: i64,
    pub agent: String,
    pub adapter: AdapterMode,
    pub state: SessionState,
    pub resume_token: Option<String>,
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-protocol`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-protocol/
git commit -m "feat(protocol): add domain types for projects, workspaces, sessions"
```

---

### Task 3: SessionEvent + RPC envelopes in helm-protocol

**Files:**
- Create: `crates/helm-protocol/src/events.rs`, `crates/helm-protocol/src/rpc.rs`
- Modify: `crates/helm-protocol/src/lib.rs`

**Interfaces:**
- Consumes: `SessionState` from Task 2.
- Produces:
  - `SessionEvent` enum (tagged `type`, snake_case) and `EventEnvelope { session_id: i64, seq: i64, event: SessionEvent }` — the store appends these; the bus broadcasts them; adapters (Plan 2) construct them.
  - `RpcRequest { id: u64, method: String, params: serde_json::Value }`, `RpcResponse { id: u64, result: Option<Value>, error: Option<RpcError> }`, `RpcError { code: i32, message: String }`, `ServerMessage` (untagged union of `RpcResponse` | `EventPush { event: EventEnvelope }`).
  - Error codes: `-32600` invalid request, `-32601` method not found, `-32602` invalid params, `-32000` engine error.

- [ ] **Step 1: Write failing tests**

`crates/helm-protocol/src/events.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_event_is_internally_tagged() {
        let e = SessionEvent::Message { role: "assistant".into(), text: "hi".into() };
        let v: serde_json::Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "message");
        assert_eq!(v["role"], "assistant");
    }

    #[test]
    fn envelope_round_trips() {
        let env = EventEnvelope {
            session_id: 7,
            seq: 42,
            event: SessionEvent::Status { state: helm_protocol_session_state_running() },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert_eq!(serde_json::from_str::<EventEnvelope>(&json).unwrap(), env);
    }

    fn helm_protocol_session_state_running() -> crate::SessionState {
        crate::SessionState::Running
    }
}
```

`crates/helm-protocol/src/rpc.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_message_distinguishes_response_from_push() {
        let resp = r#"{"id":1,"result":{"ok":true},"error":null}"#;
        let push = r#"{"event":{"session_id":1,"seq":1,"event":{"type":"status","state":"running"}}}"#;
        assert!(matches!(serde_json::from_str::<ServerMessage>(resp).unwrap(), ServerMessage::Response(_)));
        assert!(matches!(serde_json::from_str::<ServerMessage>(push).unwrap(), ServerMessage::Push(_)));
    }

    #[test]
    fn request_defaults_params_to_null() {
        let req: RpcRequest = serde_json::from_str(r#"{"id":5,"method":"ping"}"#).unwrap();
        assert_eq!(req.method, "ping");
        assert!(req.params.is_null());
    }
}
```

Update `crates/helm-protocol/src/lib.rs`:
```rust
pub mod domain;
pub mod events;
pub mod rpc;
pub use domain::*;
pub use events::*;
pub use rpc::*;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-protocol`
Expected: FAIL to compile — `SessionEvent`, `EventEnvelope`, `ServerMessage`, `RpcRequest` not defined.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-protocol/src/events.rs`:
```rust
use crate::SessionState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    Message { role: String, text: String },
    ToolCall { name: String, input: serde_json::Value, output: Option<String> },
    PermissionRequest { request_id: String, description: String },
    Cost { model: String, input_tokens: u64, output_tokens: u64, cost_usd: f64 },
    Status { state: SessionState },
    PtyOutput { data_base64: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub session_id: i64,
    pub seq: i64,
    pub event: SessionEvent,
}
```

Prepend to `crates/helm-protocol/src/rpc.rs`:
```rust
use crate::EventEnvelope;
use serde::{Deserialize, Serialize};

pub const ERR_INVALID_REQUEST: i32 = -32600;
pub const ERR_METHOD_NOT_FOUND: i32 = -32601;
pub const ERR_INVALID_PARAMS: i32 = -32602;
pub const ERR_ENGINE: i32 = -32000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub id: u64,
    pub result: Option<serde_json::Value>,
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventPush {
    pub event: EventEnvelope,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Response(RpcResponse),
    Push(EventPush),
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-protocol`
Expected: all tests PASS (3 from Task 2 + 4 new).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-protocol/
git commit -m "feat(protocol): add session events and rpc envelope types"
```

---

### Task 4: Store — schema + projects

**Files:**
- Create: `crates/helm-core/src/store.rs`, `crates/helm-core/src/error.rs`
- Modify: `crates/helm-core/src/lib.rs`

**Interfaces:**
- Consumes: `Project` from helm-protocol.
- Produces: `Store::open(path: &Path) -> Result<Store, CoreError>`, `Store::create_project(name: &str, repo_path: &str, base_branch: &str, setup_script: Option<&str>) -> Result<Project, CoreError>`, `Store::list_projects() -> Result<Vec<Project>, CoreError>`, `Store::get_project(id: i64) -> Result<Project, CoreError>`. `CoreError` (thiserror) with variants `Db`, `NotFound`, `Git`, `DirtyWorktree`, `Setup` — later tasks add usages, not variants.

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/lib.rs`:
```rust
pub mod error;
pub mod store;
pub use error::CoreError;
pub use store::Store;
```

`crates/helm-core/src/error.rs`:
```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0} not found")]
    NotFound(String),
    #[error("git command failed: {0}")]
    Git(String),
    #[error("worktree has uncommitted changes: {0}")]
    DirtyWorktree(String),
    #[error("setup script failed: {0}")]
    Setup(String),
}
```

Tests at the bottom of `crates/helm-core/src/store.rs`:
```rust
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
        let p = store.create_project("helm", "/tmp/helm", "main", None).unwrap();
        assert_eq!(p.name, "helm");
        assert!(p.id > 0);
        let all = store.list_projects().unwrap();
        assert_eq!(all, vec![p]);
    }

    #[test]
    fn get_missing_project_is_not_found() {
        let (_dir, store) = temp_store();
        assert!(matches!(store.get_project(999), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn reopening_preserves_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("helm.db");
        Store::open(&path).unwrap().create_project("a", "/r", "main", Some("make setup")).unwrap();
        let p = &Store::open(&path).unwrap().list_projects().unwrap()[0];
        assert_eq!(p.setup_script.as_deref(), Some("make setup"));
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core`
Expected: FAIL to compile — `Store` not defined.

- [ ] **Step 3: Implement**

Top of `crates/helm-core/src/store.rs`:
```rust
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
        Ok(Store { conn: Mutex::new(conn) })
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add sqlite store with schema and project queries"
```

---

### Task 5: Store — workspaces + sessions

**Files:**
- Modify: `crates/helm-core/src/store.rs`

**Interfaces:**
- Consumes: schema from Task 4; `Workspace`, `WorkspaceStatus`, `Session`, `SessionState`, `AdapterMode` from helm-protocol.
- Produces:
  - `Store::create_workspace(project_id: i64, name: &str, branch: &str, worktree_path: &str, base_branch: &str) -> Result<Workspace, CoreError>` (status starts `Active`)
  - `Store::list_workspaces(project_id: i64) -> Result<Vec<Workspace>, CoreError>`
  - `Store::get_workspace(id: i64) -> Result<Workspace, CoreError>`
  - `Store::set_workspace_status(id: i64, status: WorkspaceStatus) -> Result<(), CoreError>`
  - `Store::create_session(workspace_id: i64, agent: &str, adapter: AdapterMode) -> Result<Session, CoreError>` (state starts `Starting`)
  - `Store::list_sessions(workspace_id: i64) -> Result<Vec<Session>, CoreError>`
  - `Store::set_session_state(id: i64, state: SessionState) -> Result<(), CoreError>`
  - `Store::set_session_resume_token(id: i64, token: &str) -> Result<(), CoreError>`

Enums are stored as their serde snake_case strings via `serde_json::to_value(x).as_str()` — one helper `enum_str` / `enum_from_str` pair, no hand-written match tables.

- [ ] **Step 1: Write failing tests**

Append inside `mod tests` in `crates/helm-core/src/store.rs`:
```rust
    use helm_protocol::{AdapterMode, SessionState, WorkspaceStatus};

    fn seeded(store: &Store) -> i64 {
        store.create_project("p", "/r", "main", None).unwrap().id
    }

    #[test]
    fn workspace_lifecycle() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "feat-x", "helm/feat-x", "/wt/feat-x", "main").unwrap();
        assert_eq!(w.status, WorkspaceStatus::Active);
        store.set_workspace_status(w.id, WorkspaceStatus::Archived).unwrap();
        assert_eq!(store.get_workspace(w.id).unwrap().status, WorkspaceStatus::Archived);
        assert_eq!(store.list_workspaces(pid).unwrap().len(), 1);
    }

    #[test]
    fn session_lifecycle() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s = store.create_session(w.id, "claude-code", AdapterMode::Structured).unwrap();
        assert_eq!(s.state, SessionState::Starting);
        store.set_session_state(s.id, SessionState::Running).unwrap();
        store.set_session_resume_token(s.id, "sess-abc123").unwrap();
        let got = &store.list_sessions(w.id).unwrap()[0];
        assert_eq!(got.state, SessionState::Running);
        assert_eq!(got.resume_token.as_deref(), Some("sess-abc123"));
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core`
Expected: FAIL to compile — methods not defined.

- [ ] **Step 3: Implement**

Add to `crates/helm-core/src/store.rs` (inside `impl Store`, plus the two helpers at module level):
```rust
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
        let rows = stmt.query_map([project_id], row_to_workspace)?.collect::<Result<Vec<_>, _>>()?;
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
        let rows = stmt.query_map([workspace_id], row_to_session)?.collect::<Result<Vec<_>, _>>()?;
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
```

Module-level helpers and row mappers (same file):
```rust
fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).unwrap().as_str().unwrap().to_string()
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
```

Update the `use` line at the top of the file:
```rust
use helm_protocol::{AdapterMode, Project, Session, SessionState, Workspace, WorkspaceStatus};
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core`
Expected: 5 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add workspace and session store queries"
```

---

### Task 6: Store — append-only event log

**Files:**
- Modify: `crates/helm-core/src/store.rs`

**Interfaces:**
- Consumes: `SessionEvent`, `EventEnvelope` from helm-protocol; sessions from Task 5.
- Produces:
  - `Store::append_event(session_id: i64, event: &SessionEvent) -> Result<EventEnvelope, CoreError>` — assigns the next per-session `seq` (starting at 1) atomically.
  - `Store::events_since(session_id: i64, after_seq: i64) -> Result<Vec<EventEnvelope>, CoreError>` — events with `seq > after_seq`, ascending. `after_seq = 0` returns everything.

- [ ] **Step 1: Write failing tests**

Append inside `mod tests`:
```rust
    use helm_protocol::SessionEvent;

    #[test]
    fn events_get_sequential_seq_per_session() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s1 = store.create_session(w.id, "claude-code", AdapterMode::Structured).unwrap();
        let s2 = store.create_session(w.id, "codex", AdapterMode::Structured).unwrap();

        let e1 = store.append_event(s1.id, &SessionEvent::Status { state: SessionState::Running }).unwrap();
        let e2 = store.append_event(s1.id, &SessionEvent::Message { role: "user".into(), text: "go".into() }).unwrap();
        let other = store.append_event(s2.id, &SessionEvent::Status { state: SessionState::Running }).unwrap();

        assert_eq!((e1.seq, e2.seq, other.seq), (1, 2, 1));
    }

    #[test]
    fn events_since_filters_and_orders() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let s = store.create_session(w.id, "claude-code", AdapterMode::Structured).unwrap();
        for i in 0..5 {
            store.append_event(s.id, &SessionEvent::Message { role: "assistant".into(), text: format!("m{i}") }).unwrap();
        }
        let tail = store.events_since(s.id, 3).unwrap();
        assert_eq!(tail.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![4, 5]);
        assert_eq!(store.events_since(s.id, 0).unwrap().len(), 5);
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core`
Expected: FAIL to compile — `append_event` not defined.

- [ ] **Step 3: Implement**

Add to `impl Store` (and add `EventEnvelope, SessionEvent` to the `use helm_protocol::{...}` line):
```rust
    pub fn append_event(&self, session_id: i64, event: &SessionEvent) -> Result<EventEnvelope, CoreError> {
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
        Ok(EventEnvelope { session_id, seq, event: event.clone() })
    }

    pub fn events_since(&self, session_id: i64, after_seq: i64) -> Result<Vec<EventEnvelope>, CoreError> {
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
        Ok(rows
            .into_iter()
            .map(|(seq, payload)| EventEnvelope {
                session_id,
                seq,
                event: serde_json::from_str(&payload).expect("stored event payload is valid json"),
            })
            .collect())
    }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core`
Expected: 7 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add append-only per-session event log"
```

---

### Task 7: Event bus

**Files:**
- Create: `crates/helm-core/src/bus.rs`
- Modify: `crates/helm-core/src/lib.rs`

**Interfaces:**
- Consumes: `EventEnvelope` from helm-protocol.
- Produces: `EventBus::new() -> EventBus`, `EventBus::publish(&self, env: EventEnvelope)`, `EventBus::subscribe(&self) -> tokio::sync::broadcast::Receiver<EventEnvelope>`. Publishing with zero subscribers must not error. Capacity 1024; slow subscribers get `RecvError::Lagged` and are expected to catch up via `Store::events_since` (that contract matters in Task 12).

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/bus.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::{SessionEvent, SessionState};

    fn env(seq: i64) -> EventEnvelope {
        EventEnvelope { session_id: 1, seq, event: SessionEvent::Status { state: SessionState::Running } }
    }

    #[tokio::test]
    async fn subscriber_receives_published_events() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        bus.publish(env(1));
        assert_eq!(rx.recv().await.unwrap().seq, 1);
    }

    #[tokio::test]
    async fn publish_without_subscribers_does_not_panic() {
        let bus = EventBus::new();
        bus.publish(env(1)); // must not panic or error
    }

    #[tokio::test]
    async fn multiple_subscribers_each_get_events() {
        let bus = EventBus::new();
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        bus.publish(env(7));
        assert_eq!(a.recv().await.unwrap().seq, 7);
        assert_eq!(b.recv().await.unwrap().seq, 7);
    }
}
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub mod bus;
pub use bus::EventBus;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core`
Expected: FAIL to compile — `EventBus` not defined.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-core/src/bus.rs`:
```rust
use helm_protocol::EventEnvelope;
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<EventEnvelope>,
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        EventBus { tx }
    }

    pub fn publish(&self, env: EventEnvelope) {
        // Err means no active subscribers — that's fine, events are already persisted.
        let _ = self.tx.send(env);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.tx.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core`
Expected: all pass (7 store + 3 bus).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add broadcast event bus"
```

---

### Task 8: Worktree manager — create

**Files:**
- Create: `crates/helm-core/src/worktree.rs`, `crates/helm-core/src/git.rs`
- Modify: `crates/helm-core/src/lib.rs`

**Interfaces:**
- Consumes: `CoreError::Git`.
- Produces:
  - `git::run(dir: &Path, args: &[&str]) -> Result<String, CoreError>` — runs `git -C <dir> <args>`, returns trimmed stdout, maps non-zero exit to `CoreError::Git(stderr)`. Used by every git-touching feature from here on (checkpoints and diffs in Plan 2 reuse it).
  - `WorktreeManager::new(root: PathBuf) -> WorktreeManager` (root = directory that will hold all worktrees, e.g. `~/.helm/worktrees`).
  - `WorktreeManager::create(&self, repo_path: &Path, base_branch: &str, branch: &str) -> Result<PathBuf, CoreError>` — creates `<root>/<branch-with-slashes-as-dashes>`, new branch from `base_branch`, returns the worktree path.

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/worktree.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Creates a real git repo with one commit on `main`.
    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        sh(&["init", "-b", "main"]);
        sh(&["config", "user.email", "test@helm.local"]);
        sh(&["config", "user.name", "Helm Test"]);
        std::fs::write(dir.path().join("README.md"), "# test\n").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-m", "init"]);
        dir
    }

    #[tokio::test]
    async fn create_makes_worktree_on_new_branch() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let mgr = WorktreeManager::new(root.path().to_path_buf());

        let wt = mgr.create(repo.path(), "main", "helm/feat-x").await.unwrap();

        assert!(wt.join("README.md").exists());
        let branch = crate::git::run(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]).await.unwrap();
        assert_eq!(branch, "helm/feat-x");
    }

    #[tokio::test]
    async fn create_fails_cleanly_for_missing_base() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let mgr = WorktreeManager::new(root.path().to_path_buf());
        let err = mgr.create(repo.path(), "no-such-branch", "helm/x").await.unwrap_err();
        assert!(matches!(err, crate::CoreError::Git(_)));
    }
}
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub mod git;
pub mod worktree;
pub use worktree::WorktreeManager;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core worktree`
Expected: FAIL to compile — `WorktreeManager`, `git::run` not defined.

- [ ] **Step 3: Implement**

`crates/helm-core/src/git.rs`:
```rust
use crate::CoreError;
use std::path::Path;

/// Run a git command in `dir`; return trimmed stdout or CoreError::Git(stderr).
pub async fn run(dir: &Path, args: &[&str]) -> Result<String, CoreError> {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .await
        .map_err(|e| CoreError::Git(format!("failed to spawn git: {e}")))?;
    if !out.status.success() {
        return Err(CoreError::Git(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
```

Prepend to `crates/helm-core/src/worktree.rs`:
```rust
use crate::{git, CoreError};
use std::path::{Path, PathBuf};

pub struct WorktreeManager {
    root: PathBuf,
}

impl WorktreeManager {
    pub fn new(root: PathBuf) -> Self {
        WorktreeManager { root }
    }

    pub async fn create(
        &self,
        repo_path: &Path,
        base_branch: &str,
        branch: &str,
    ) -> Result<PathBuf, CoreError> {
        std::fs::create_dir_all(&self.root)
            .map_err(|e| CoreError::Git(format!("cannot create worktree root: {e}")))?;
        let dir_name = branch.replace('/', "-");
        let wt_path = self.root.join(dir_name);
        let wt_str = wt_path.to_string_lossy();
        git::run(
            repo_path,
            &["worktree", "add", "-b", branch, &wt_str, base_branch],
        )
        .await?;
        Ok(wt_path)
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core worktree`
Expected: 2 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add git helper and worktree creation"
```

---

### Task 9: Worktree manager — dirty check, remove, diff stat

**Files:**
- Modify: `crates/helm-core/src/worktree.rs`

**Interfaces:**
- Consumes: `git::run`, `WorktreeManager` from Task 8.
- Produces:
  - `WorktreeManager::is_dirty(&self, worktree_path: &Path) -> Result<bool, CoreError>` — true if `git status --porcelain` is non-empty.
  - `WorktreeManager::remove(&self, repo_path: &Path, worktree_path: &Path) -> Result<(), CoreError>` — refuses with `CoreError::DirtyWorktree` if dirty; otherwise `git worktree remove`.
  - `WorktreeManager::diff_stat(&self, worktree_path: &Path, base_branch: &str) -> Result<(u32, u32), CoreError>` — (additions, deletions) vs merge-base with `base_branch`, from `git diff --numstat <base>...HEAD` plus uncommitted changes via `git diff --numstat` (sum both).

- [ ] **Step 1: Write failing tests**

Append inside `mod tests` in `worktree.rs`:
```rust
    async fn make_worktree(repo: &tempfile::TempDir, root: &tempfile::TempDir) -> (WorktreeManager, std::path::PathBuf) {
        let mgr = WorktreeManager::new(root.path().to_path_buf());
        let wt = mgr.create(repo.path(), "main", "helm/t").await.unwrap();
        (mgr, wt)
    }

    #[tokio::test]
    async fn dirty_detection_and_remove_refusal() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let (mgr, wt) = make_worktree(&repo, &root).await;

        assert!(!mgr.is_dirty(&wt).await.unwrap());
        std::fs::write(wt.join("new.txt"), "x").unwrap();
        assert!(mgr.is_dirty(&wt).await.unwrap());

        let err = mgr.remove(repo.path(), &wt).await.unwrap_err();
        assert!(matches!(err, crate::CoreError::DirtyWorktree(_)));

        std::fs::remove_file(wt.join("new.txt")).unwrap();
        mgr.remove(repo.path(), &wt).await.unwrap();
        assert!(!wt.exists());
    }

    #[tokio::test]
    async fn diff_stat_counts_committed_and_uncommitted() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let (mgr, wt) = make_worktree(&repo, &root).await;

        std::fs::write(wt.join("a.txt"), "one\ntwo\n").unwrap();
        crate::git::run(&wt, &["add", "."]).await.unwrap();
        crate::git::run(&wt, &["commit", "-m", "add a"]).await.unwrap();
        std::fs::write(wt.join("b.txt"), "three\n").unwrap(); // uncommitted, untracked

        let (add, del) = mgr.diff_stat(&wt, "main").await.unwrap();
        assert_eq!(add, 3); // two committed lines + one untracked line
        assert_eq!(del, 0);
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core worktree`
Expected: FAIL to compile — methods not defined.

- [ ] **Step 3: Implement**

Add to `impl WorktreeManager`:
```rust
    pub async fn is_dirty(&self, worktree_path: &Path) -> Result<bool, CoreError> {
        let out = git::run(worktree_path, &["status", "--porcelain"]).await?;
        Ok(!out.is_empty())
    }

    pub async fn remove(&self, repo_path: &Path, worktree_path: &Path) -> Result<(), CoreError> {
        if self.is_dirty(worktree_path).await? {
            return Err(CoreError::DirtyWorktree(
                worktree_path.to_string_lossy().to_string(),
            ));
        }
        let wt_str = worktree_path.to_string_lossy();
        git::run(repo_path, &["worktree", "remove", &wt_str]).await?;
        Ok(())
    }

    pub async fn diff_stat(
        &self,
        worktree_path: &Path,
        base_branch: &str,
    ) -> Result<(u32, u32), CoreError> {
        let range = format!("{base_branch}...HEAD");
        let committed = git::run(worktree_path, &["diff", "--numstat", &range]).await?;
        let uncommitted = git::run(worktree_path, &["diff", "--numstat", "HEAD"]).await?;
        // Untracked files: count their lines as additions.
        let untracked = git::run(
            worktree_path,
            &["ls-files", "--others", "--exclude-standard"],
        )
        .await?;

        let (mut add, mut del) = (0u32, 0u32);
        for line in committed.lines().chain(uncommitted.lines()) {
            let mut parts = line.split_whitespace();
            add += parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            del += parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        }
        for file in untracked.lines().filter(|l| !l.is_empty()) {
            if let Ok(content) = std::fs::read_to_string(worktree_path.join(file)) {
                add += content.lines().count() as u32;
            }
        }
        Ok((add, del))
    }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core worktree`
Expected: 4 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add worktree dirty check, safe remove, diff stat"
```

---

### Task 10: Engine facade

**Files:**
- Create: `crates/helm-core/src/engine.rs`
- Modify: `crates/helm-core/src/lib.rs`

**Interfaces:**
- Consumes: `Store` (Tasks 4-6), `EventBus` (Task 7), `WorktreeManager` (Tasks 8-9).
- Produces (this is the exact surface helmd dispatches to in Task 11, and Plan 2 adapters build on):
  - `Engine::new(db_path: &Path, worktree_root: PathBuf) -> Result<Engine, CoreError>`
  - `Engine::create_project(&self, name: &str, repo_path: &str, base_branch: &str, setup_script: Option<&str>) -> Result<Project, CoreError>`
  - `Engine::list_projects(&self) -> Result<Vec<Project>, CoreError>`
  - `Engine::create_workspace(&self, project_id: i64, name: &str) -> Result<Workspace, CoreError>` (async) — branch is `helm/<name>`, creates the worktree, runs the project's setup script (if any) with `sh -c` in the worktree (failure → `CoreError::Setup`, workspace still created, error reported to caller).
  - `Engine::list_workspaces(&self, project_id: i64) -> Result<Vec<Workspace>, CoreError>`
  - `Engine::archive_workspace(&self, workspace_id: i64) -> Result<(), CoreError>` (async) — removes worktree (refusing if dirty), sets status Archived.
  - `Engine::workspace_diff_stat(&self, workspace_id: i64) -> Result<(u32, u32), CoreError>` (async)
  - `Engine::create_session(&self, workspace_id: i64, agent: &str, adapter: AdapterMode) -> Result<Session, CoreError>`
  - `Engine::list_sessions(&self, workspace_id: i64) -> Result<Vec<Session>, CoreError>`
  - `Engine::emit(&self, session_id: i64, event: SessionEvent) -> Result<EventEnvelope, CoreError>` — persist to store, then publish on bus. **The single write path for all session events**; Plan 2 adapters call only this.
  - `Engine::events_since(&self, session_id: i64, after_seq: i64) -> Result<Vec<EventEnvelope>, CoreError>`
  - `Engine::subscribe(&self) -> broadcast::Receiver<EventEnvelope>`

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/engine.rs` (bottom):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command;

    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        sh(&["init", "-b", "main"]);
        sh(&["config", "user.email", "test@helm.local"]);
        sh(&["config", "user.name", "Helm Test"]);
        std::fs::write(dir.path().join("README.md"), "# test\n").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-m", "init"]);
        dir
    }

    fn temp_engine() -> (tempfile::TempDir, Engine) {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(&dir.path().join("helm.db"), dir.path().join("worktrees")).unwrap();
        (dir, engine)
    }

    #[tokio::test]
    async fn create_workspace_creates_worktree_and_runs_setup() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", Some("echo ran > setup-marker.txt"))
            .unwrap();

        let w = engine.create_workspace(p.id, "feat-x").await.unwrap();

        assert_eq!(w.branch, "helm/feat-x");
        let wt = std::path::Path::new(&w.worktree_path);
        assert!(wt.join("README.md").exists());
        assert!(wt.join("setup-marker.txt").exists());
    }

    #[tokio::test]
    async fn emit_persists_and_broadcasts() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "a").await.unwrap();
        let s = engine.create_session(w.id, "claude-code", AdapterMode::Structured).unwrap();

        let mut rx = engine.subscribe();
        let env = engine.emit(s.id, SessionEvent::Status { state: SessionState::Running }).unwrap();

        assert_eq!(env.seq, 1);
        assert_eq!(rx.recv().await.unwrap(), env);
        assert_eq!(engine.events_since(s.id, 0).unwrap(), vec![env]);
    }

    #[tokio::test]
    async fn archive_refuses_dirty_then_succeeds_when_clean() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "b").await.unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);

        std::fs::write(wt.join("junk.txt"), "x").unwrap();
        assert!(matches!(
            engine.archive_workspace(w.id).await,
            Err(CoreError::DirtyWorktree(_))
        ));

        std::fs::remove_file(wt.join("junk.txt")).unwrap();
        engine.archive_workspace(w.id).await.unwrap();
        assert!(!wt.exists());
    }
}
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub mod engine;
pub use engine::Engine;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core engine`
Expected: FAIL to compile — `Engine` not defined.

- [ ] **Step 3: Implement**

Top of `crates/helm-core/src/engine.rs`:
```rust
use crate::{CoreError, EventBus, Store, WorktreeManager};
use helm_protocol::{
    AdapterMode, EventEnvelope, Project, Session, SessionEvent, Workspace, WorkspaceStatus,
};
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;

pub struct Engine {
    store: Store,
    bus: EventBus,
    worktrees: WorktreeManager,
}

impl Engine {
    pub fn new(db_path: &Path, worktree_root: PathBuf) -> Result<Self, CoreError> {
        Ok(Engine {
            store: Store::open(db_path)?,
            bus: EventBus::new(),
            worktrees: WorktreeManager::new(worktree_root),
        })
    }

    pub fn create_project(
        &self,
        name: &str,
        repo_path: &str,
        base_branch: &str,
        setup_script: Option<&str>,
    ) -> Result<Project, CoreError> {
        self.store.create_project(name, repo_path, base_branch, setup_script)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, CoreError> {
        self.store.list_projects()
    }

    pub async fn create_workspace(&self, project_id: i64, name: &str) -> Result<Workspace, CoreError> {
        let project = self.store.get_project(project_id)?;
        let branch = format!("helm/{name}");
        let wt_path = self
            .worktrees
            .create(Path::new(&project.repo_path), &project.base_branch, &branch)
            .await?;
        let workspace = self.store.create_workspace(
            project_id,
            name,
            &branch,
            &wt_path.to_string_lossy(),
            &project.base_branch,
        )?;
        if let Some(script) = &project.setup_script {
            run_setup_script(&wt_path, script).await?;
        }
        Ok(workspace)
    }

    pub fn list_workspaces(&self, project_id: i64) -> Result<Vec<Workspace>, CoreError> {
        self.store.list_workspaces(project_id)
    }

    pub async fn archive_workspace(&self, workspace_id: i64) -> Result<(), CoreError> {
        let workspace = self.store.get_workspace(workspace_id)?;
        let project = self.store.get_project(workspace.project_id)?;
        self.worktrees
            .remove(Path::new(&project.repo_path), Path::new(&workspace.worktree_path))
            .await?;
        self.store.set_workspace_status(workspace_id, WorkspaceStatus::Archived)
    }

    pub async fn workspace_diff_stat(&self, workspace_id: i64) -> Result<(u32, u32), CoreError> {
        let workspace = self.store.get_workspace(workspace_id)?;
        self.worktrees
            .diff_stat(Path::new(&workspace.worktree_path), &workspace.base_branch)
            .await
    }

    pub fn create_session(
        &self,
        workspace_id: i64,
        agent: &str,
        adapter: AdapterMode,
    ) -> Result<Session, CoreError> {
        self.store.get_workspace(workspace_id)?;
        self.store.create_session(workspace_id, agent, adapter)
    }

    pub fn list_sessions(&self, workspace_id: i64) -> Result<Vec<Session>, CoreError> {
        self.store.list_sessions(workspace_id)
    }

    /// The single write path for session events: persist, then broadcast.
    pub fn emit(&self, session_id: i64, event: SessionEvent) -> Result<EventEnvelope, CoreError> {
        let env = self.store.append_event(session_id, &event)?;
        self.bus.publish(env.clone());
        Ok(env)
    }

    pub fn events_since(&self, session_id: i64, after_seq: i64) -> Result<Vec<EventEnvelope>, CoreError> {
        self.store.events_since(session_id, after_seq)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.bus.subscribe()
    }
}

async fn run_setup_script(worktree: &Path, script: &str) -> Result<(), CoreError> {
    let out = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(worktree)
        .output()
        .await
        .map_err(|e| CoreError::Setup(format!("failed to spawn: {e}")))?;
    if !out.status.success() {
        return Err(CoreError::Setup(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(())
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core`
Expected: all helm-core tests PASS (store 7, bus 3, worktree 4, engine 3).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add engine facade composing store, bus, worktrees"
```

---

### Task 11: helmd — socket server with RPC dispatch

**Files:**
- Create: `crates/helmd/src/server.rs`
- Modify: `crates/helmd/src/main.rs`

**Interfaces:**
- Consumes: `Engine` (Task 10), all helm-protocol types.
- Produces: `server::serve(engine: std::sync::Arc<Engine>, listener: tokio::net::UnixListener) -> anyhow::Result<()>` — accept loop; per-connection ndjson read/dispatch/respond. Methods (params/results as JSON, all wrapped in `RpcResponse`):
  - `ping` → `"pong"`
  - `version` → `{"version": "<CARGO_PKG_VERSION>"}`
  - `project.create` `{name, repo_path, base_branch, setup_script?}` → `Project`
  - `project.list` → `[Project]`
  - `workspace.create` `{project_id, name}` → `Workspace`
  - `workspace.list` `{project_id}` → `[Workspace]`
  - `workspace.archive` `{workspace_id}` → `null`
  - `workspace.diff_stat` `{workspace_id}` → `{"additions": u32, "deletions": u32}`
  - `session.create` `{workspace_id, agent, adapter}` → `Session`
  - `session.list` `{workspace_id}` → `[Session]`
  - `session.events` `{session_id, after_seq}` → `[EventEnvelope]`
  - Unknown method → error `-32601`; malformed JSON line → error `-32600` with id 0; bad params → `-32602`; engine failure → `-32000` with the `CoreError` message.
- Task 12 adds `events.subscribe` on this same connection loop.

- [ ] **Step 1: Write failing integration test**

Create `crates/helmd/tests/rpc.rs`:
```rust
use helm_protocol::{RpcRequest, RpcResponse};
use std::process::Command;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

fn temp_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let sh = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap();
        assert!(out.status.success());
    };
    sh(&["init", "-b", "main"]);
    sh(&["config", "user.email", "t@t"]);
    sh(&["config", "user.name", "T"]);
    std::fs::write(dir.path().join("f"), "x").unwrap();
    sh(&["add", "."]);
    sh(&["commit", "-m", "init"]);
    dir
}

async fn start_server(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let engine = helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt")).unwrap();
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(Arc::new(engine), listener));
    sock
}

async fn call(stream: &mut BufReader<UnixStream>, id: u64, method: &str, params: serde_json::Value) -> RpcResponse {
    let req = serde_json::to_string(&RpcRequest { id, method: method.into(), params }).unwrap();
    stream.get_mut().write_all(format!("{req}\n").as_bytes()).await.unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn full_project_workspace_flow_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let pong = call(&mut c, 1, "ping", serde_json::Value::Null).await;
    assert_eq!(pong.result.unwrap(), serde_json::json!("pong"));

    let p = call(&mut c, 2, "project.create", serde_json::json!({
        "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
    })).await;
    let project_id = p.result.unwrap()["id"].as_i64().unwrap();

    let w = call(&mut c, 3, "workspace.create", serde_json::json!({
        "project_id": project_id, "name": "feat-y"
    })).await;
    assert_eq!(w.result.as_ref().unwrap()["branch"], "helm/feat-y");

    let unknown = call(&mut c, 4, "nope", serde_json::Value::Null).await;
    assert_eq!(unknown.error.unwrap().code, helm_protocol::ERR_METHOD_NOT_FOUND);
}

#[tokio::test]
async fn malformed_line_gets_invalid_request_error() {
    let dir = tempfile::tempdir().unwrap();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    c.get_mut().write_all(b"not json\n").await.unwrap();
    let mut line = String::new();
    c.read_line(&mut line).await.unwrap();
    let resp: RpcResponse = serde_json::from_str(&line).unwrap();
    assert_eq!(resp.error.unwrap().code, helm_protocol::ERR_INVALID_REQUEST);
}
```

Make helmd a lib+bin so tests can import it. Add to `crates/helmd/Cargo.toml`:
```toml
[lib]
name = "helmd"
path = "src/lib.rs"

[[bin]]
name = "helmd"
path = "src/main.rs"
```

Create `crates/helmd/src/lib.rs`:
```rust
pub mod server;
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helmd`
Expected: FAIL to compile — `helmd::server::serve` not defined.

- [ ] **Step 3: Implement the server**

`crates/helmd/src/server.rs`:
```rust
use helm_core::{CoreError, Engine};
use helm_protocol::*;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

pub async fn serve(engine: Arc<Engine>, listener: UnixListener) -> anyhow::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        let engine = engine.clone();
        tokio::spawn(async move {
            let _ = handle_connection(engine, stream).await;
        });
    }
}

async fn handle_connection(engine: Arc<Engine>, stream: UnixStream) -> anyhow::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    // All outbound lines (responses + event pushes) go through one channel so
    // concurrent writers never interleave partial lines.
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(line) = out_rx.recv().await {
            if write_half.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            break; // client disconnected
        }
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<RpcRequest>(&line) {
            Ok(req) => {
                let id = req.id;
                match dispatch(&engine, &req).await {
                    Ok(result) => RpcResponse { id, result: Some(result), error: None },
                    Err(err) => RpcResponse { id, result: None, error: Some(err) },
                }
            }
            Err(_) => RpcResponse {
                id: 0,
                result: None,
                error: Some(RpcError { code: ERR_INVALID_REQUEST, message: "invalid json".into() }),
            },
        };
        out_tx.send(serde_json::to_string(&response)?)?;
    }
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

fn engine_err(e: CoreError) -> RpcError {
    RpcError { code: ERR_ENGINE, message: e.to_string() }
}

fn bad_params(msg: &str) -> RpcError {
    RpcError { code: ERR_INVALID_PARAMS, message: msg.into() }
}

fn field_i64(params: &Value, key: &str) -> Result<i64, RpcError> {
    params[key].as_i64().ok_or_else(|| bad_params(&format!("missing integer field `{key}`")))
}

fn field_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, RpcError> {
    params[key].as_str().ok_or_else(|| bad_params(&format!("missing string field `{key}`")))
}

async fn dispatch(engine: &Arc<Engine>, req: &RpcRequest) -> Result<Value, RpcError> {
    let p = &req.params;
    match req.method.as_str() {
        "ping" => Ok(json!("pong")),
        "version" => Ok(json!({ "version": env!("CARGO_PKG_VERSION") })),
        "project.create" => {
            let project = engine
                .create_project(
                    field_str(p, "name")?,
                    field_str(p, "repo_path")?,
                    field_str(p, "base_branch")?,
                    p["setup_script"].as_str(),
                )
                .map_err(engine_err)?;
            Ok(serde_json::to_value(project).unwrap())
        }
        "project.list" => Ok(serde_json::to_value(engine.list_projects().map_err(engine_err)?).unwrap()),
        "workspace.create" => {
            let workspace = engine
                .create_workspace(field_i64(p, "project_id")?, field_str(p, "name")?)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(workspace).unwrap())
        }
        "workspace.list" => {
            let list = engine.list_workspaces(field_i64(p, "project_id")?).map_err(engine_err)?;
            Ok(serde_json::to_value(list).unwrap())
        }
        "workspace.archive" => {
            engine.archive_workspace(field_i64(p, "workspace_id")?).await.map_err(engine_err)?;
            Ok(Value::Null)
        }
        "workspace.diff_stat" => {
            let (additions, deletions) = engine
                .workspace_diff_stat(field_i64(p, "workspace_id")?)
                .await
                .map_err(engine_err)?;
            Ok(json!({ "additions": additions, "deletions": deletions }))
        }
        "session.create" => {
            let adapter: AdapterMode = serde_json::from_value(p["adapter"].clone())
                .map_err(|_| bad_params("adapter must be \"structured\" or \"pty\""))?;
            let session = engine
                .create_session(field_i64(p, "workspace_id")?, field_str(p, "agent")?, adapter)
                .map_err(engine_err)?;
            Ok(serde_json::to_value(session).unwrap())
        }
        "session.list" => {
            let list = engine.list_sessions(field_i64(p, "workspace_id")?).map_err(engine_err)?;
            Ok(serde_json::to_value(list).unwrap())
        }
        "session.events" => {
            let events = engine
                .events_since(field_i64(p, "session_id")?, p["after_seq"].as_i64().unwrap_or(0))
                .map_err(engine_err)?;
            Ok(serde_json::to_value(events).unwrap())
        }
        // events.subscribe is handled in handle_connection (Task 12), never here.
        _ => Err(RpcError { code: ERR_METHOD_NOT_FOUND, message: format!("unknown method `{}`", req.method) }),
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helmd`
Expected: 2 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helmd/
git commit -m "feat(daemon): add unix socket ndjson rpc server"
```

---

### Task 12: helmd — event subscription with catch-up

**Files:**
- Modify: `crates/helmd/src/server.rs`
- Test: `crates/helmd/tests/rpc.rs`

**Interfaces:**
- Consumes: `Engine::subscribe`, `Engine::events_since`, the `out_tx` writer channel from Task 11.
- Produces: `events.subscribe` RPC method, params `{session_id?: i64, after_seq?: i64}`. It is handled as a special case in `handle_connection` (NOT in `dispatch`) so the write order on the single outbound channel is guaranteed: **response line first, then backlog pushes, then live pushes**.
  - Responds `{"subscribed": true}`; on backlog read failure responds with an `ERR_ENGINE` error and pushes nothing.
  - If `session_id` given, pushes historical events (`events_since(session_id, after_seq)`) as `EventPush` lines, then live events filtered to that session (deduped by seq). Without a filter, no backlog — all sessions' live events.
  - Pushes are `ServerMessage::Push` — a JSON line `{"event": {...}}` with no `id` field.
  - On broadcast lag (`RecvError::Lagged`), the forwarder re-syncs by pushing `events_since` from the last seq it delivered (only possible when a `session_id` filter exists; otherwise it just continues — clients without a filter re-sync per-session on demand).

- [ ] **Step 1: Write failing test**

Append to `crates/helmd/tests/rpc.rs`:
```rust
use helm_protocol::ServerMessage;

#[tokio::test]
async fn subscribe_delivers_backlog_then_live_events() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();

    // Build engine directly so we can emit events server-side.
    let engine = Arc::new(helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt")).unwrap());
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine.create_project("demo", &repo.path().to_string_lossy(), "main", None).unwrap();
    let w = engine.create_workspace(p.id, "sub").await.unwrap();
    let s = engine.create_session(w.id, "claude-code", helm_protocol::AdapterMode::Structured).unwrap();
    engine.emit(s.id, helm_protocol::SessionEvent::Message { role: "user".into(), text: "backlog".into() }).unwrap();

    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    let resp = call(&mut c, 1, "events.subscribe", serde_json::json!({
        "session_id": s.id, "after_seq": 0
    })).await;
    assert_eq!(resp.result.unwrap()["subscribed"], true);

    // Backlog event arrives first.
    let mut line = String::new();
    c.read_line(&mut line).await.unwrap();
    let ServerMessage::Push(push) = serde_json::from_str::<ServerMessage>(&line).unwrap() else {
        panic!("expected push, got: {line}");
    };
    assert_eq!(push.event.seq, 1);

    // Then a live event.
    engine.emit(s.id, helm_protocol::SessionEvent::Message { role: "user".into(), text: "live".into() }).unwrap();
    line.clear();
    c.read_line(&mut line).await.unwrap();
    let ServerMessage::Push(push) = serde_json::from_str::<ServerMessage>(&line).unwrap() else {
        panic!("expected push, got: {line}");
    };
    assert_eq!(push.event.seq, 2);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helmd subscribe`
Expected: FAIL — the `call` for `events.subscribe` returns error `-32601` (unknown method), so `resp.result.unwrap()` panics.

- [ ] **Step 3: Implement subscription**

In `handle_connection`, intercept the method before generic dispatch. Replace the `Ok(req) => { ... }` arm with:
```rust
            Ok(req) => {
                let id = req.id;
                if req.method == "events.subscribe" {
                    // Special-cased so the outbound order is guaranteed:
                    // response first, then backlog pushes, then live pushes.
                    subscribe_and_respond(engine.clone(), out_tx.clone(), &req);
                    continue;
                }
                match dispatch(&engine, &req).await {
                    Ok(result) => RpcResponse { id, result: Some(result), error: None },
                    Err(err) => RpcResponse { id, result: None, error: Some(err) },
                }
            }
```

Add the subscription functions:
```rust
fn subscribe_and_respond(
    engine: Arc<Engine>,
    out_tx: mpsc::UnboundedSender<String>,
    req: &RpcRequest,
) {
    let session_filter = req.params["session_id"].as_i64();
    let after_seq = req.params["after_seq"].as_i64().unwrap_or(0);

    // Subscribe BEFORE reading the backlog so no event falls in the gap;
    // seq dedupe below handles any overlap.
    let mut rx = engine.subscribe();

    let backlog = match session_filter {
        Some(sid) => match engine.events_since(sid, after_seq) {
            Ok(events) => events,
            Err(e) => {
                let resp = RpcResponse { id: req.id, result: None, error: Some(engine_err(e)) };
                let _ = out_tx.send(serde_json::to_string(&resp).unwrap());
                return;
            }
        },
        None => Vec::new(),
    };

    // 1. Response line.
    let resp = RpcResponse { id: req.id, result: Some(json!({ "subscribed": true })), error: None };
    let _ = out_tx.send(serde_json::to_string(&resp).unwrap());
    // 2. Backlog pushes.
    let mut last_seq: i64 = backlog.last().map(|e| e.seq).unwrap_or(after_seq);
    for env in &backlog {
        let _ = push(&out_tx, env);
    }
    // 3. Live pushes.
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(env) => {
                    if let Some(sid) = session_filter {
                        if env.session_id != sid || env.seq <= last_seq {
                            continue;
                        }
                        last_seq = env.seq;
                    }
                    if push(&out_tx, &env).is_err() {
                        break; // client gone
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if let Some(sid) = session_filter {
                        if let Ok(missed) = engine.events_since(sid, last_seq) {
                            for env in missed {
                                last_seq = env.seq;
                                if push(&out_tx, &env).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn push(out_tx: &mpsc::UnboundedSender<String>, env: &EventEnvelope) -> Result<(), ()> {
    let msg = serde_json::to_string(&EventPush { event: env.clone() }).map_err(|_| ())?;
    out_tx.send(msg).map_err(|_| ())
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helmd`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helmd/
git commit -m "feat(daemon): add event subscription with backlog catch-up"
```

---

### Task 13: helmd binary — socket lifecycle + graceful shutdown

**Files:**
- Modify: `crates/helmd/src/main.rs`

**Interfaces:**
- Consumes: `server::serve` (Task 11).
- Produces: the `helmd` binary. Behavior:
  - Data dir: `$HELM_DATA_DIR` if set, else `~/.helm`. Contains `helm.db`, `worktrees/`, `helmd.sock`.
  - Refuses to start if another daemon answers `ping` on the socket ("helmd already running"); replaces a stale socket file that doesn't answer.
  - `Ctrl-C` / SIGTERM removes the socket file and exits 0.
  - The Tauri shell (Plan 3) will spawn this binary and connect to `~/.helm/helmd.sock` — no protocol beyond what Tasks 11-12 define.

- [ ] **Step 1: Write the binary**

`crates/helmd/src/main.rs`:
```rust
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data_dir = std::env::var("HELM_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs::home_dir().expect("no home directory").join(".helm"));
    std::fs::create_dir_all(&data_dir)?;
    let sock_path = data_dir.join("helmd.sock");

    // Detect a live daemon; clean up a stale socket.
    if sock_path.exists() {
        if ping(&sock_path).await {
            anyhow::bail!("helmd already running at {}", sock_path.display());
        }
        std::fs::remove_file(&sock_path)?;
    }

    let engine = Arc::new(helm_core::Engine::new(
        &data_dir.join("helm.db"),
        data_dir.join("worktrees"),
    )?);
    let listener = UnixListener::bind(&sock_path)?;
    eprintln!("helmd {} listening on {}", env!("CARGO_PKG_VERSION"), sock_path.display());

    tokio::select! {
        result = helmd::server::serve(engine, listener) => result?,
        _ = tokio::signal::ctrl_c() => {
            eprintln!("helmd: shutting down");
        }
    }
    let _ = std::fs::remove_file(&sock_path);
    Ok(())
}

async fn ping(sock_path: &std::path::Path) -> bool {
    let Ok(stream) = UnixStream::connect(sock_path).await else {
        return false;
    };
    let mut reader = BufReader::new(stream);
    if reader
        .get_mut()
        .write_all(b"{\"id\":0,\"method\":\"ping\"}\n")
        .await
        .is_err()
    {
        return false;
    }
    let mut line = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(1), reader.read_line(&mut line))
        .await
        .map(|r| r.is_ok() && line.contains("pong"))
        .unwrap_or(false)
}
```

- [ ] **Step 2: Smoke-test manually**

Run (first terminal): `HELM_DATA_DIR=/tmp/helm-smoke cargo run -p helmd`
Expected: `helmd 0.1.0 listening on /tmp/helm-smoke/helmd.sock`

Run (second terminal):
```bash
printf '{"id":1,"method":"ping"}\n{"id":2,"method":"version"}\n' | nc -U /tmp/helm-smoke/helmd.sock
```
Expected output:
```
{"id":1,"result":"pong","error":null}
{"id":2,"result":{"version":"0.1.0"},"error":null}
```

Run (second terminal): `HELM_DATA_DIR=/tmp/helm-smoke cargo run -p helmd`
Expected: exits non-zero with `helmd already running at /tmp/helm-smoke/helmd.sock`.

Ctrl-C the first terminal; verify `/tmp/helm-smoke/helmd.sock` is gone.

- [ ] **Step 3: Run the full workspace check**

Run: `cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace`
Expected: fmt clean, clippy clean, all tests PASS.

- [ ] **Step 4: Commit**

```bash
git add crates/helmd/
git commit -m "feat(daemon): add helmd binary with socket lifecycle and shutdown"
```

---

## Done means

- `cargo test --workspace` green; `cargo clippy --workspace` warning-clean.
- A human can start `helmd`, create a project + workspace over `nc`, see a real git worktree appear on a `helm/<name>` branch, and stream events over a second connection.
- Plan 2 (agent adapters: PTY + Claude stream-json + Codex, checkpoints, cost meter) builds on `Engine::emit` / `Engine::create_session` without touching this plan's code except adding modules.
