# Helm Phase 2 — Session Runtime + PTY Adapter Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make helmd actually run agents: a session runtime that spawns any CLI in a workspace PTY, streams its output as events, accepts input/interrupts over RPC, snapshots the worktree before each turn (checkpoints), and records usage — plus the three hardening fixes deferred from the Phase 1 final review.

**Architecture:** `helm-core` gains a config loader (`~/.helm/config.toml` agent definitions), a `checkpoint` module (git tree snapshots via a temp index, kept alive by refs), a `pty` adapter (portable-pty; blocking reader/writer threads bridged to tokio), and a `Runtime` (session-id → live handle map) folded into `Engine` as `start_session` / `send_to_session` / `interrupt_session`. `helmd` exposes these as `session.start/send/interrupt`, `checkpoint.list/restore`, `usage.summary`. Structured adapters (Claude stream-json, Codex) are Plan 3 — they will plug into the same Runtime and `Engine::emit`.

**Tech Stack:** Existing workspace + new deps: `portable-pty = "0.8"`, `base64 = "0.22"`, `toml = "0.8"` (all in helm-core).

## Global Constraints

- macOS only; Unix APIs fine. Rust edition 2021.
- All session events flow through `Engine::emit` — the single write path (persist then broadcast). Adapters never touch Store or EventBus directly.
- PTY output goes on the wire as `SessionEvent::PtyOutput { data_base64 }` (base64 of raw bytes).
- Checkpoint = full snapshot of the worktree (tracked + untracked, gitignore respected) as a commit object reachable from `refs/helm/checkpoints/<short-sha>`; restore brings back snapshot files but deliberately does NOT delete files created after the snapshot (documented v1 limitation).
- Tests deterministic: temp dirs, throwaway git repos, `cat`/`sh` as PTY guinea pigs with `tokio::time::timeout` guards — never real agent CLIs.
- `cargo fmt` before every commit; `cargo clippy --workspace -- -D warnings` clean at the end of each task; Conventional Commits, subject < 72 chars; plain `git commit` (repo config sets the author — NEVER pass `--author`).
- RPC param conventions from Phase 1: required ints via `field_i64`, required strings via `field_str`, optional ints via `optional_field_i64` (present-but-malformed → -32602). Engine failures → -32000.

---

### Task 1: Harden `Engine::emit` ordering under concurrency

**Files:**
- Modify: `crates/helm-core/src/engine.rs`

**Interfaces:**
- Consumes: existing `Engine::emit`, `Store::append_event`, `EventBus::publish`.
- Produces: same signature `emit(&self, session_id: i64, event: SessionEvent) -> Result<EventEnvelope, CoreError>`, now guaranteeing bus publish order matches seq order per session (an `emit_lock: std::sync::Mutex<()>` field held across persist+publish; no await inside).

- [ ] **Step 1: Write the failing test**

Append inside `mod tests` in `crates/helm-core/src/engine.rs`:
```rust
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_emits_broadcast_in_seq_order() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "c").await.unwrap();
        let s = engine.create_session(w.id, "claude-code", AdapterMode::Structured).unwrap();

        let mut rx = engine.subscribe();
        let engine = std::sync::Arc::new(engine);
        let mut handles = Vec::new();
        for i in 0..50 {
            let e = engine.clone();
            let sid = s.id;
            handles.push(tokio::task::spawn_blocking(move || {
                e.emit(sid, SessionEvent::Message { role: "assistant".into(), text: format!("m{i}") }).unwrap();
            }));
        }
        for h in handles {
            h.await.unwrap();
        }

        let mut last = 0;
        for _ in 0..50 {
            let env = rx.recv().await.unwrap();
            assert_eq!(env.seq, last + 1, "bus order must match seq order");
            last = env.seq;
        }
    }
```

Note: `temp_engine()` returns `(TempDir, Engine)`; wrap the engine in `Arc` inside the test as shown.

- [ ] **Step 2: Run test to verify it fails (or flakes)**

Run: `cargo test -p helm-core concurrent_emits -- --nocapture` (run it 5 times: `for i in 1 2 3 4 5; do cargo test -p helm-core concurrent_emits || break; done`)
Expected: intermittent FAIL — persist and publish are not atomic, so two threads can publish out of seq order. (If it passes all 5 runs before the fix, note that in your report and proceed — the fix makes the guarantee structural instead of lucky.)

- [ ] **Step 3: Implement the fix**

In `crates/helm-core/src/engine.rs`, add a field and hold it across persist+publish:
```rust
pub struct Engine {
    store: Store,
    bus: EventBus,
    worktrees: WorktreeManager,
    emit_lock: std::sync::Mutex<()>,
}
```
Initialize `emit_lock: std::sync::Mutex::new(())` in `Engine::new`. Change `emit`:
```rust
    /// The single write path for session events: persist, then broadcast.
    /// The lock makes persist+publish atomic so bus order always matches seq order.
    pub fn emit(&self, session_id: i64, event: SessionEvent) -> Result<EventEnvelope, CoreError> {
        let _guard = self.emit_lock.lock().unwrap();
        let env = self.store.append_event(session_id, &event)?;
        self.bus.publish(env.clone());
        Ok(env)
    }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `for i in 1 2 3 4 5; do cargo test -p helm-core concurrent_emits || break; done && cargo test -p helm-core`
Expected: PASS all 5 runs; full helm-core suite green.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "fix(core): make emit persist+publish atomic for seq-ordered broadcast"
```

---

### Task 2: Fix subscription forwarder leak on client disconnect

**Files:**
- Modify: `crates/helmd/src/server.rs`
- Test: `crates/helmd/tests/rpc.rs`

**Interfaces:**
- Consumes: existing `handle_connection`, `subscribe_and_respond`.
- Produces: `subscribe_and_respond(engine, out_tx, req, shutdown: std::sync::Arc<tokio::sync::Notify>)` — the forwarder task exits promptly when the connection's read loop ends, instead of parking until the next broadcast. Also document (comment) the conscious Phase-2 decision to keep the unbounded `out_tx` for a single local client.

- [ ] **Step 1: Write the failing-ish regression test**

Append to `crates/helmd/tests/rpc.rs`:
```rust
#[tokio::test]
async fn abrupt_disconnect_of_subscriber_does_not_wedge_server() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt")).unwrap());
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine.create_project("demo", &repo.path().to_string_lossy(), "main", None).unwrap();
    let w = engine.create_workspace(p.id, "leak").await.unwrap();
    let s = engine.create_session(w.id, "x", helm_protocol::AdapterMode::Pty).unwrap();

    // Subscribe, then drop the connection without reading anything more.
    {
        let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
        let resp = call(&mut c, 1, "events.subscribe", serde_json::json!({"session_id": s.id, "after_seq": 0})).await;
        assert_eq!(resp.result.unwrap()["subscribed"], true);
    } // dropped here

    // Give the server a beat to notice, then emit with NO subscribers reading.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    engine.emit(s.id, helm_protocol::SessionEvent::Message { role: "user".into(), text: "after".into() }).unwrap();

    // Server must still serve fresh connections correctly.
    let mut c2 = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    let pong = call(&mut c2, 1, "ping", serde_json::Value::Null).await;
    assert_eq!(pong.result.unwrap(), serde_json::json!("pong"));
    let events = call(&mut c2, 2, "session.events", serde_json::json!({"session_id": s.id, "after_seq": 0})).await;
    assert_eq!(events.result.unwrap().as_array().unwrap().len(), 1);
}
```

- [ ] **Step 2: Run test to verify current behavior**

Run: `cargo test -p helmd abrupt_disconnect`
Expected: PASS even before the fix (the leak is invisible black-box) — this is a regression guard. The real fix is verified by code review + the structural change below. Note this in your report.

- [ ] **Step 3: Implement the shutdown signal**

In `crates/helmd/src/server.rs`:

In `handle_connection`, create the notify before the read loop and trigger it after:
```rust
    let shutdown = std::sync::Arc::new(tokio::sync::Notify::new());
```
Pass it to the subscribe call site:
```rust
                if req.method == "events.subscribe" {
                    subscribe_and_respond(engine.clone(), out_tx.clone(), &req, shutdown.clone());
                    continue;
                }
```
After the read loop ends (client disconnected), before `drop(out_tx)`:
```rust
    shutdown.notify_waiters();
    drop(out_tx);
    let _ = writer.await;
```

Change `subscribe_and_respond` signature and the forwarder loop:
```rust
fn subscribe_and_respond(
    engine: Arc<Engine>,
    out_tx: mpsc::UnboundedSender<String>,
    req: &RpcRequest,
    shutdown: std::sync::Arc<tokio::sync::Notify>,
) {
```
and wrap the live loop's recv in a select. Create the `Notified` future ONCE, outside the loop, and pin it — recreating it per iteration races against `notify_waiters` (a notification fired between iterations would be missed):
```rust
    tokio::spawn(async move {
        let notified = shutdown.notified();
        tokio::pin!(notified);
        loop {
            let recv = tokio::select! {
                r = rx.recv() => r,
                _ = &mut notified => break, // connection closed — exit promptly
            };
            match recv {
                // ... existing Ok / Lagged / Closed arms unchanged ...
            }
        }
        // NOTE: if notify_waiters fires before this future's first poll, the
        // wakeup can be missed — the old exit path (push send fails on the
        // next event) remains as the fallback, so worst case degrades to the
        // pre-fix behavior instead of leaking forever.
    });
```
Also add above the `out_tx` channel creation in `handle_connection`:
```rust
    // NOTE (Phase 2 decision): out_tx is deliberately unbounded. helmd serves a
    // single local client; a bounded channel + drop/re-sync policy is deferred
    // until remote clients exist. Revisit before any networked transport.
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helmd && cargo test --workspace`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helmd/
git commit -m "fix(daemon): stop subscription forwarder promptly on client disconnect"
```

---

### Task 3: Config loader — agent definitions

**Files:**
- Create: `crates/helm-core/src/config.rs`
- Modify: `crates/helm-core/src/lib.rs`, `crates/helm-core/Cargo.toml`

**Interfaces:**
- Consumes: `AdapterMode` from helm-protocol.
- Produces:
  - `AgentDef { pub name: String, pub command: String, pub args: Vec<String>, pub adapter: AdapterMode }` (serde Deserialize+Serialize+Clone+Debug+PartialEq).
  - `HelmConfig { pub agents: Vec<AgentDef> }` with `HelmConfig::load(path: &Path) -> Result<HelmConfig, CoreError>` — missing file → built-in defaults; parse error → `CoreError::Setup(msg)`.
  - `HelmConfig::default()` — defaults: `claude` → command `claude`, args `[]`, adapter Pty; `codex` → command `codex`, args `[]`, adapter Pty. (Structured modes arrive in Plan 3; defaulting to Pty keeps them usable today.)
  - `HelmConfig::agent(&self, name: &str) -> Option<&AgentDef>`.
- Add to `crates/helm-core/Cargo.toml` `[dependencies]`: `toml = "0.8"`. Also add `toml = "0.8"` to the root `Cargo.toml` `[workspace.dependencies]` and reference it as `toml.workspace = true`.

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/config.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::AdapterMode;

    #[test]
    fn missing_file_yields_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = HelmConfig::load(&dir.path().join("nope.toml")).unwrap();
        assert!(cfg.agent("claude").is_some());
        assert!(cfg.agent("codex").is_some());
        assert_eq!(cfg.agent("claude").unwrap().adapter, AdapterMode::Pty);
    }

    #[test]
    fn custom_agents_parse_and_override_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, r#"
[[agents]]
name = "aider"
command = "aider"
args = ["--no-auto-commits"]
adapter = "pty"

[[agents]]
name = "claude"
command = "/opt/claude/bin/claude"
args = []
adapter = "pty"
"#).unwrap();
        let cfg = HelmConfig::load(&path).unwrap();
        let aider = cfg.agent("aider").unwrap();
        assert_eq!(aider.args, vec!["--no-auto-commits"]);
        assert_eq!(cfg.agent("claude").unwrap().command, "/opt/claude/bin/claude");
        assert!(cfg.agent("codex").is_some(), "defaults not named in file remain");
    }

    #[test]
    fn malformed_toml_is_setup_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "not [ valid").unwrap();
        assert!(matches!(HelmConfig::load(&path), Err(crate::CoreError::Setup(_))));
    }
}
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub mod config;
pub use config::{AgentDef, HelmConfig};
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core config`
Expected: FAIL to compile — `HelmConfig` not defined.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-core/src/config.rs`:
```rust
use crate::CoreError;
use helm_protocol::AdapterMode;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentDef {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub adapter: AdapterMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelmConfig {
    #[serde(default)]
    pub agents: Vec<AgentDef>,
}

impl Default for HelmConfig {
    fn default() -> Self {
        let builtin = |name: &str| AgentDef {
            name: name.into(),
            command: name.into(),
            args: Vec::new(),
            adapter: AdapterMode::Pty,
        };
        HelmConfig { agents: vec![builtin("claude"), builtin("codex")] }
    }
}

impl HelmConfig {
    /// Load from path; missing file -> defaults; user-named agents override
    /// same-named defaults, unnamed defaults are kept.
    pub fn load(path: &Path) -> Result<Self, CoreError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)
            .map_err(|e| CoreError::Setup(format!("cannot read config: {e}")))?;
        let parsed: HelmConfig = toml::from_str(&raw)
            .map_err(|e| CoreError::Setup(format!("invalid config.toml: {e}")))?;
        let mut merged = parsed;
        for default in Self::default().agents {
            if !merged.agents.iter().any(|a| a.name == default.name) {
                merged.agents.push(default);
            }
        }
        Ok(merged)
    }

    pub fn agent(&self, name: &str) -> Option<&AgentDef> {
        self.agents.iter().find(|a| a.name == name)
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core config`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock crates/helm-core/
git commit -m "feat(core): add config loader with agent definitions"
```

---

### Task 4: Protocol + store — checkpoints and usage tables

**Files:**
- Modify: `crates/helm-protocol/src/domain.rs`, `crates/helm-core/src/store.rs`

**Interfaces:**
- Consumes: existing schema/`Store`.
- Produces:
  - Protocol types: `Checkpoint { pub id: i64, pub workspace_id: i64, pub sha: String, pub reason: String, pub created_at: String }`, `UsageRow { pub session_id: i64, pub model: String, pub input_tokens: i64, pub output_tokens: i64, pub cost_usd: f64 }`, `UsageSummary { pub input_tokens: i64, pub output_tokens: i64, pub cost_usd: f64 }` (all serde derive, PartialEq, Clone, Debug).
  - Schema additions (append to the `SCHEMA` const — `CREATE TABLE IF NOT EXISTS` makes this a safe migration for existing DBs):
    ```sql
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
    ```
  - Store methods: `create_checkpoint(workspace_id: i64, sha: &str, reason: &str) -> Result<Checkpoint, CoreError>`, `list_checkpoints(workspace_id: i64) -> Result<Vec<Checkpoint>, CoreError>` (newest first), `get_checkpoint(id: i64) -> Result<Checkpoint, CoreError>` (NotFound mapping), `insert_usage(session_id: i64, model: &str, input_tokens: i64, output_tokens: i64, cost_usd: f64) -> Result<(), CoreError>`, `usage_summary(workspace_id: Option<i64>) -> Result<UsageSummary, CoreError>` (None = all workspaces; joins usage→sessions).

- [ ] **Step 1: Write failing tests**

Append inside `mod tests` in `crates/helm-core/src/store.rs`:
```rust
    #[test]
    fn checkpoint_crud() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store.create_workspace(pid, "a", "b", "/c", "main").unwrap();
        let c1 = store.create_checkpoint(w.id, "abc123", "before turn 1").unwrap();
        let _c2 = store.create_checkpoint(w.id, "def456", "before turn 2").unwrap();
        assert!(c1.id > 0);
        let list = store.list_checkpoints(w.id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].sha, "def456", "newest first");
        assert_eq!(store.get_checkpoint(c1.id).unwrap().reason, "before turn 1");
        assert!(matches!(store.get_checkpoint(9999), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn usage_summary_scopes_by_workspace() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w1 = store.create_workspace(pid, "a", "b1", "/c1", "main").unwrap();
        let w2 = store.create_workspace(pid, "b", "b2", "/c2", "main").unwrap();
        let s1 = store.create_session(w1.id, "claude", AdapterMode::Structured).unwrap();
        let s2 = store.create_session(w2.id, "codex", AdapterMode::Structured).unwrap();
        store.insert_usage(s1.id, "claude-fable-5", 100, 50, 0.10).unwrap();
        store.insert_usage(s1.id, "claude-fable-5", 200, 60, 0.20).unwrap();
        store.insert_usage(s2.id, "gpt-5", 400, 70, 0.40).unwrap();

        let w1_sum = store.usage_summary(Some(w1.id)).unwrap();
        assert_eq!((w1_sum.input_tokens, w1_sum.output_tokens), (300, 110));
        assert!((w1_sum.cost_usd - 0.30).abs() < 1e-9);

        let all = store.usage_summary(None).unwrap();
        assert_eq!(all.input_tokens, 700);
    }

    #[test]
    fn usage_summary_empty_is_zero() {
        let (_dir, store) = temp_store();
        let sum = store.usage_summary(None).unwrap();
        assert_eq!((sum.input_tokens, sum.output_tokens, sum.cost_usd), (0, 0, 0.0));
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core store`
Expected: FAIL to compile — types/methods not defined.

- [ ] **Step 3: Implement**

Add to `crates/helm-protocol/src/domain.rs`:
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub id: i64,
    pub workspace_id: i64,
    pub sha: String,
    pub reason: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    pub session_id: i64,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: f64,
}
```

Append the two tables to the `SCHEMA` const in `crates/helm-core/src/store.rs` (SQL exactly as in Interfaces above), extend the `use helm_protocol::{...}` line with `Checkpoint, UsageSummary`, and add to `impl Store`:
```rust
    pub fn create_checkpoint(&self, workspace_id: i64, sha: &str, reason: &str) -> Result<Checkpoint, CoreError> {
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
        let rows = stmt.query_map([workspace_id], row_to_checkpoint)?.collect::<Result<Vec<_>, _>>()?;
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
```
And the row mapper at module level:
```rust
fn row_to_checkpoint(row: &rusqlite::Row<'_>) -> rusqlite::Result<Checkpoint> {
    Ok(Checkpoint {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        sha: row.get(2)?,
        reason: row.get(3)?,
        created_at: row.get(4)?,
    })
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core store && cargo test -p helm-protocol`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-protocol/ crates/helm-core/
git commit -m "feat(core): add checkpoint and usage tables with queries"
```

---

### Task 5: Checkpoint git module — snapshot + restore

**Files:**
- Create: `crates/helm-core/src/checkpoint.rs`
- Modify: `crates/helm-core/src/git.rs`, `crates/helm-core/src/lib.rs`

**Interfaces:**
- Consumes: `git::run` (Task 8 of Plan 1).
- Produces:
  - `git::run_with_env(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<String, CoreError>` — same as `run` plus env vars on the child.
  - `checkpoint::snapshot(worktree: &Path) -> Result<String, CoreError>` — full snapshot (tracked + untracked, gitignore respected) using a temp `GIT_INDEX_FILE`; creates a commit object parented on HEAD, pins it via `refs/helm/checkpoints/<first-12-of-sha>`, returns the full sha. Does NOT touch the real index, HEAD, or working tree.
  - `checkpoint::restore(worktree: &Path, sha: &str) -> Result<(), CoreError>` — `git restore --source <sha> --worktree --staged -- .` (brings back snapshot files; files created after the snapshot survive — documented v1 limitation, comment it in code).

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/checkpoint.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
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
        std::fs::write(dir.path().join("a.txt"), "original\n").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-m", "init"]);
        dir
    }

    #[tokio::test]
    async fn snapshot_captures_tracked_and_untracked_without_touching_state() {
        let repo = temp_repo();
        std::fs::write(repo.path().join("a.txt"), "modified\n").unwrap();
        std::fs::write(repo.path().join("new.txt"), "untracked\n").unwrap();

        let sha = snapshot(repo.path()).await.unwrap();
        assert_eq!(sha.len(), 40);

        // Real index/status untouched: a.txt modified, new.txt still untracked.
        let status = crate::git::run(repo.path(), &["status", "--porcelain"]).await.unwrap();
        assert!(status.contains(" M a.txt"));
        assert!(status.contains("?? new.txt"));

        // Snapshot tree contains both files with snapshot content.
        let shown = crate::git::run(repo.path(), &["show", &format!("{sha}:new.txt")]).await.unwrap();
        assert_eq!(shown, "untracked");

        // Pinning ref exists.
        let refs = crate::git::run(repo.path(), &["for-each-ref", "refs/helm/checkpoints/"]).await.unwrap();
        assert!(refs.contains(&sha));
    }

    #[tokio::test]
    async fn restore_brings_back_snapshot_content() {
        let repo = temp_repo();
        std::fs::write(repo.path().join("a.txt"), "checkpoint state\n").unwrap();
        let sha = snapshot(repo.path()).await.unwrap();

        std::fs::write(repo.path().join("a.txt"), "agent broke this\n").unwrap();
        restore(repo.path(), &sha).await.unwrap();

        assert_eq!(std::fs::read_to_string(repo.path().join("a.txt")).unwrap(), "checkpoint state\n");
    }
}
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub mod checkpoint;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core checkpoint`
Expected: FAIL to compile — `snapshot`, `restore`, `run_with_env` not defined.

- [ ] **Step 3: Implement**

Add to `crates/helm-core/src/git.rs`:
```rust
/// Like `run`, but with extra environment variables on the child process.
pub async fn run_with_env(
    dir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<String, CoreError> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| CoreError::Git(format!("failed to spawn git: {e}")))?;
    if !out.status.success() {
        return Err(CoreError::Git(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
```

Prepend to `crates/helm-core/src/checkpoint.rs`:
```rust
use crate::{git, CoreError};
use std::path::Path;

/// Snapshot the full worktree state (tracked + untracked, gitignore respected)
/// as a commit object, without touching the real index, HEAD, or working tree.
/// The commit is pinned via refs/helm/checkpoints/<sha12> so gc never eats it.
pub async fn snapshot(worktree: &Path) -> Result<String, CoreError> {
    let tmp_index = tempfile::Builder::new()
        .prefix("helm-checkpoint-index-")
        .tempfile()
        .map_err(|e| CoreError::Git(format!("cannot create temp index: {e}")))?;
    // git add refuses an existing empty file as index — hand it just a path.
    let index_path = tmp_index.path().to_string_lossy().to_string();
    drop(tmp_index); // remove the empty file, keep the unique path

    let env: &[(&str, &str)] = &[("GIT_INDEX_FILE", &index_path)];
    git::run_with_env(worktree, &["add", "-A"], env).await?;
    let tree = git::run_with_env(worktree, &["write-tree"], env).await?;
    let head = git::run(worktree, &["rev-parse", "HEAD"]).await?;
    let sha = git::run(
        worktree,
        &["commit-tree", &tree, "-p", &head, "-m", "helm checkpoint"],
    )
    .await?;
    let _ = std::fs::remove_file(&index_path);
    let refname = format!("refs/helm/checkpoints/{}", &sha[..12]);
    git::run(worktree, &["update-ref", &refname, &sha]).await?;
    Ok(sha)
}

/// Restore snapshot files into the working tree (and index).
/// v1 limitation (deliberate): files created AFTER the snapshot are left in
/// place — we never delete user files on restore.
pub async fn restore(worktree: &Path, sha: &str) -> Result<(), CoreError> {
    git::run(
        worktree,
        &["restore", "--source", sha, "--worktree", "--staged", "--", "."],
    )
    .await?;
    Ok(())
}
```

Note: `tempfile` is currently a dev-dependency of helm-core; `snapshot` uses it at runtime — move `tempfile.workspace = true` from `[dev-dependencies]` to `[dependencies]` in `crates/helm-core/Cargo.toml` (keep it out of dev-deps to avoid duplication).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core checkpoint && cargo test -p helm-core`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add checkpoint snapshot and restore via temp index"
```

---

### Task 6: PTY adapter

**Files:**
- Create: `crates/helm-core/src/adapters/mod.rs`, `crates/helm-core/src/adapters/pty.rs`
- Modify: `crates/helm-core/src/lib.rs`, `crates/helm-core/Cargo.toml`, root `Cargo.toml`

**Interfaces:**
- Consumes: `Engine::emit` (via `Arc<Engine>` passed in), `SessionEvent::{PtyOutput, Status}`, `SessionState`.
- Produces:
  - `adapters::AdapterMsg` enum: `Write(String)` (raw bytes to the PTY), `Interrupt` (writes 0x03 / ctrl-c), `Kill` (hard-kills the child).
  - `adapters::pty::spawn(engine: Arc<Engine>, session_id: i64, worktree: PathBuf, command: String, args: Vec<String>) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError>` — spawns the process in a PTY with cwd=worktree; emits `Status { state: Running }` immediately, `PtyOutput { data_base64 }` for every output chunk, and a final `Status` (`Done` on exit 0, `Errored` otherwise; the Runtime upgrades this to `Interrupted` — Task 7). Dropping the sender kills nothing by itself; `Kill` does.
  - The blocking↔async bridge: reader thread (`std::thread`) reads 8KB chunks → tokio mpsc; writer thread owns the PTY writer + child killer and drains the `AdapterMsg` channel with `blocking_recv`.
- Deps: add to root `[workspace.dependencies]`: `portable-pty = "0.8"`, `base64 = "0.22"`; add both as `.workspace = true` in helm-core `[dependencies]`.

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/adapters/pty.rs` (tests at bottom):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use base64::Engine as _;
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;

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

    async fn setup() -> (tempfile::TempDir, tempfile::TempDir, Arc<Engine>, i64, std::path::PathBuf) {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::new(&dir.path().join("db"), dir.path().join("wt")).unwrap());
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "pty").await.unwrap();
        let s = engine.create_session(w.id, "cat", AdapterMode::Pty).unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);
        (repo, dir, engine, s.id, wt)
    }

    fn decoded_output(events: &[helm_protocol::EventEnvelope]) -> String {
        let mut bytes = Vec::new();
        for env in events {
            if let SessionEvent::PtyOutput { data_base64 } = &env.event {
                bytes.extend(base64::engine::general_purpose::STANDARD.decode(data_base64).unwrap());
            }
        }
        String::from_utf8_lossy(&bytes).to_string()
    }

    async fn wait_for_state(engine: &Engine, sid: i64, state: SessionState) -> Vec<helm_protocol::EventEnvelope> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let events = engine.events_since(sid, 0).unwrap();
                if events.iter().any(|e| matches!(&e.event, SessionEvent::Status { state: s } if *s == state)) {
                    return events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("timed out waiting for session state")
    }

    #[tokio::test]
    async fn cat_echoes_input_and_exits_done_on_eof() {
        let (_r, _d, engine, sid, wt) = setup().await;
        let tx = spawn(engine.clone(), sid, wt, "cat".into(), vec![]).unwrap();

        tx.send(AdapterMsg::Write("hello-helm\n".into())).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(AdapterMsg::Write("\u{4}".into())).unwrap(); // ctrl-d: EOF

        let events = wait_for_state(&engine, sid, SessionState::Done).await;
        assert!(decoded_output(&events).contains("hello-helm"));
        assert!(events.iter().any(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::Running })));
    }

    #[tokio::test]
    async fn nonzero_exit_is_errored() {
        let (_r, _d, engine, sid, wt) = setup().await;
        let _tx = spawn(engine.clone(), sid, wt, "sh".into(), vec!["-c".into(), "exit 3".into()]).unwrap();
        wait_for_state(&engine, sid, SessionState::Errored).await;
    }

    #[tokio::test]
    async fn kill_terminates_long_running_child() {
        let (_r, _d, engine, sid, wt) = setup().await;
        let tx = spawn(engine.clone(), sid, wt, "sh".into(), vec!["-c".into(), "sleep 300".into()]).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(AdapterMsg::Kill).unwrap();
        wait_for_state(&engine, sid, SessionState::Errored).await; // killed => non-zero exit
    }
}
```

`crates/helm-core/src/adapters/mod.rs`:
```rust
pub mod pty;

/// Control messages a running adapter accepts.
#[derive(Debug)]
pub enum AdapterMsg {
    /// Raw bytes to write to the agent's stdin/PTY.
    Write(String),
    /// Send SIGINT semantics (ctrl-c byte on a PTY).
    Interrupt,
    /// Hard-kill the child process.
    Kill,
}
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub mod adapters;
pub use adapters::AdapterMsg;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core pty`
Expected: FAIL to compile — `spawn` not defined.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-core/src/adapters/pty.rs`:
```rust
use super::AdapterMsg;
use crate::{CoreError, Engine};
use base64::Engine as _;
use helm_protocol::{SessionEvent, SessionState};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

enum PtyOut {
    Data(Vec<u8>),
    Exited(bool), // success?
}

/// Spawn `command args...` inside a PTY with cwd = worktree.
/// Emits Running immediately, PtyOutput chunks, and a final Done/Errored.
pub fn spawn(
    engine: Arc<Engine>,
    session_id: i64,
    worktree: PathBuf,
    command: String,
    args: Vec<String>,
) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError> {
    let pty = native_pty_system();
    let pair = pty
        .openpty(PtySize { rows: 32, cols: 120, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| CoreError::Setup(format!("openpty failed: {e}")))?;

    let mut cmd = CommandBuilder::new(&command);
    cmd.args(&args);
    cmd.cwd(&worktree);
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| CoreError::Setup(format!("spawn {command} failed: {e}")))?;
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| CoreError::Setup(format!("pty reader: {e}")))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|e| CoreError::Setup(format!("pty writer: {e}")))?;
    let mut killer = child.clone_killer();

    engine.emit(session_id, SessionEvent::Status { state: SessionState::Running })?;

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<PtyOut>();
    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<AdapterMsg>();

    // Reader thread: PTY output -> chunks; after EOF, reap the child for its status.
    let out_tx_reader = out_tx.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break, // EOF when child exits and slave closed
                Ok(n) => {
                    if out_tx_reader.send(PtyOut::Data(buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
            }
        }
        let success = child.wait().map(|st| st.success()).unwrap_or(false);
        let _ = out_tx_reader.send(PtyOut::Exited(success));
    });

    // Writer thread: control messages -> PTY writer / killer.
    std::thread::spawn(move || {
        while let Some(msg) = in_rx.blocking_recv() {
            match msg {
                AdapterMsg::Write(s) => {
                    if writer.write_all(s.as_bytes()).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                }
                AdapterMsg::Interrupt => {
                    let _ = writer.write_all(&[0x03]).and_then(|_| writer.flush());
                }
                AdapterMsg::Kill => {
                    let _ = killer.kill();
                }
            }
        }
        // channel closed: keep master alive until here; dropping writer closes our side
    });

    // Async pump: chunks -> events. Owns `pair.master` so the PTY stays open.
    let master = pair.master;
    tokio::spawn(async move {
        let _master = master; // keep alive for the duration of the session
        while let Some(out) = out_rx.recv().await {
            match out {
                PtyOut::Data(bytes) => {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    if engine
                        .emit(session_id, SessionEvent::PtyOutput { data_base64: b64 })
                        .is_err()
                    {
                        break;
                    }
                }
                PtyOut::Exited(success) => {
                    let state = if success { SessionState::Done } else { SessionState::Errored };
                    let _ = engine.emit(session_id, SessionEvent::Status { state });
                    let _ = engine.set_session_state(session_id, state);
                    break;
                }
            }
        }
    });

    Ok(in_tx)
}
```

This requires one small Engine addition (also used by Task 7) — add to `impl Engine` in `crates/helm-core/src/engine.rs`:
```rust
    pub fn set_session_state(&self, session_id: i64, state: helm_protocol::SessionState) -> Result<(), CoreError> {
        self.store.set_session_state(session_id, state)
    }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core pty && cargo test -p helm-core`
Expected: all PASS (PTY tests take a few seconds).

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock crates/helm-core/
git commit -m "feat(core): add pty adapter streaming output as session events"
```

---

### Task 7: Runtime — Engine session lifecycle

**Files:**
- Create: `crates/helm-core/src/runtime.rs`
- Modify: `crates/helm-core/src/engine.rs`, `crates/helm-core/src/lib.rs`

**Interfaces:**
- Consumes: `adapters::pty::spawn`, `AdapterMsg`, `HelmConfig`/`AgentDef` (Task 3), `checkpoint::snapshot` (Task 5), `Store` checkpoint/usage methods (Task 4).
- Produces:
  - `Runtime { handles: tokio::sync::Mutex<HashMap<i64, mpsc::UnboundedSender<AdapterMsg>>>, interrupted: tokio::sync::Mutex<HashSet<i64>> }` with `Runtime::new()`, `register`, `sender_for`, `remove`, `mark_interrupted`, `was_interrupted` (all pub(crate); exact bodies below).
  - **Engine changes:**
    - `Engine::new(db_path: &Path, worktree_root: PathBuf, config: HelmConfig) -> Result<Engine, CoreError>` — NEW third parameter (breaking; update all existing callers/tests to pass `HelmConfig::default()`).
    - `async Engine::start_session(self: &Arc<Self>, workspace_id: i64, agent: &str) -> Result<Session, CoreError>` — resolves the agent in config (unknown → `CoreError::NotFound("agent <name>")`), creates the session row, spawns the adapter (Pty adapters only for now; a `Structured` AgentDef → `CoreError::Setup("structured adapters land in Plan 3; configure '<name>' as pty")`), registers the handle, sets state Running, returns the session.
    - `async Engine::send_to_session(&self, session_id: i64, text: &str) -> Result<(), CoreError>` — snapshots the workspace worktree (checkpoint reason `"before turn"`, recorded via `Store::create_checkpoint`) and then forwards `AdapterMsg::Write(text + "\n")`. No handle → `CoreError::NotFound("running session <id>")`.
    - `async Engine::interrupt_session(&self, session_id: i64) -> Result<(), CoreError>` — marks intent + sends `AdapterMsg::Interrupt`.
    - `emit` gains the usage hook: when the event is `SessionEvent::Cost { model, input_tokens, output_tokens, cost_usd }`, also `insert_usage` (inside the same emit_lock hold).
    - `async Engine::checkpoints(&self, workspace_id: i64) -> Result<Vec<Checkpoint>, CoreError>` and `async Engine::restore_checkpoint(&self, checkpoint_id: i64) -> Result<(), CoreError>` (looks up sha + workspace worktree, calls `checkpoint::restore`).
    - `async Engine::usage(&self, workspace_id: Option<i64>) -> Result<UsageSummary, CoreError>`.
  - Interrupted upgrade: when the PTY pump reports a non-success exit AND `runtime.was_interrupted(session_id)`, the final state is `Interrupted` not `Errored`. Implement by checking the runtime in the pump — pass a `on_exit` closure? No: keep the adapter dumb. Instead `start_session` wraps: after spawn, it also spawns a watcher task that subscribes to the bus, waits for the terminal `Status` event of this session, and if it was `Errored` but `was_interrupted` is set, emits a corrective `Status { state: Interrupted }` + `set_session_state(Interrupted)`, then `runtime.remove(session_id)`. (One extra event; the transcript stays append-only and truthful.)

- [ ] **Step 1: Write failing tests**

Append inside `mod tests` in `crates/helm-core/src/engine.rs` (and update `temp_engine()` to pass `HelmConfig::default()` — plus a variant with a custom config):
```rust
    fn temp_engine_with(config: crate::HelmConfig) -> (tempfile::TempDir, std::sync::Arc<Engine>) {
        let dir = tempfile::tempdir().unwrap();
        let engine =
            Engine::new(&dir.path().join("helm.db"), dir.path().join("worktrees"), config).unwrap();
        (dir, std::sync::Arc::new(engine))
    }

    fn cat_config() -> crate::HelmConfig {
        crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "cat".into(),
                command: "cat".into(),
                args: vec![],
                adapter: AdapterMode::Pty,
            }],
        }
    }

    #[tokio::test]
    async fn start_send_checkpoint_and_done_lifecycle() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "life").await.unwrap();

        let session = engine.start_session(w.id, "cat").await.unwrap();
        assert_eq!(session.agent, "cat");

        engine.send_to_session(session.id, "ping-pong").await.unwrap();
        // send created a checkpoint
        let cps = engine.checkpoints(w.id).await.unwrap();
        assert_eq!(cps.len(), 1);
        assert_eq!(cps[0].reason, "before turn");

        engine.send_to_session(session.id, "\u{4}").await.unwrap(); // EOF -> cat exits 0

        // wait for Done
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let evs = engine.events_since(session.id, 0).unwrap();
                if evs.iter().any(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::Done })) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn unknown_agent_is_not_found_and_structured_is_setup_error() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "bad").await.unwrap();
        assert!(matches!(engine.start_session(w.id, "nope").await, Err(CoreError::NotFound(_))));

        let (_dir2, engine2) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "claude".into(),
                command: "claude".into(),
                args: vec![],
                adapter: AdapterMode::Structured,
            }],
        });
        let p2 = engine2.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w2 = engine2.create_workspace(p2.id, "structured").await.unwrap();
        assert!(matches!(engine2.start_session(w2.id, "claude").await, Err(CoreError::Setup(_))));
    }

    #[tokio::test]
    async fn interrupt_upgrades_errored_to_interrupted() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "sleeper".into(),
                command: "sh".into(),
                args: vec!["-c".into(), "sleep 300".into()],
                adapter: AdapterMode::Pty,
            }],
        });
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "intr").await.unwrap();
        let session = engine.start_session(w.id, "sleeper").await.unwrap();

        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        engine.interrupt_session(session.id).await.unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let evs = engine.events_since(session.id, 0).unwrap();
                if evs.iter().any(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::Interrupted })) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn cost_events_record_usage() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "usage").await.unwrap();
        let s = engine.create_session(w.id, "cat", AdapterMode::Pty).unwrap();

        engine.emit(s.id, SessionEvent::Cost {
            model: "claude-fable-5".into(),
            input_tokens: 100,
            output_tokens: 40,
            cost_usd: 0.12,
        }).unwrap();

        let sum = engine.usage(Some(w.id)).await.unwrap();
        assert_eq!((sum.input_tokens, sum.output_tokens), (100, 40));
        assert!((sum.cost_usd - 0.12).abs() < 1e-9);
    }

    #[tokio::test]
    async fn restore_checkpoint_reverts_worktree_file() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "restore").await.unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);
        let session = engine.start_session(w.id, "cat").await.unwrap();

        std::fs::write(wt.join("work.txt"), "good state\n").unwrap();
        engine.send_to_session(session.id, "turn1").await.unwrap(); // checkpoint captures good state
        std::fs::write(wt.join("work.txt"), "agent broke it\n").unwrap();

        let cp = &engine.checkpoints(w.id).await.unwrap()[0];
        engine.restore_checkpoint(cp.id).await.unwrap();
        assert_eq!(std::fs::read_to_string(wt.join("work.txt")).unwrap(), "good state\n");
    }
```

Existing tests that call `Engine::new(a, b)` must be updated to `Engine::new(a, b, crate::HelmConfig::default())` — including `crates/helmd/tests/rpc.rs` (that's Task 8's file; update it here to keep the workspace compiling: mechanical two-arg → three-arg change).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core engine`
Expected: FAIL to compile — new methods/`Runtime` not defined.

- [ ] **Step 3: Implement**

`crates/helm-core/src/runtime.rs`:
```rust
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
        Runtime { handles: Mutex::new(HashMap::new()), interrupted: Mutex::new(HashSet::new()) }
    }

    pub(crate) async fn register(&self, session_id: i64, tx: mpsc::UnboundedSender<AdapterMsg>) {
        self.handles.lock().await.insert(session_id, tx);
    }

    pub(crate) async fn sender_for(&self, session_id: i64) -> Option<mpsc::UnboundedSender<AdapterMsg>> {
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
```

Add to `crates/helm-core/src/lib.rs`:
```rust
pub(crate) mod runtime;
```

In `crates/helm-core/src/engine.rs` — new fields + constructor:
```rust
pub struct Engine {
    store: Store,
    bus: EventBus,
    worktrees: WorktreeManager,
    emit_lock: std::sync::Mutex<()>,
    config: HelmConfig,
    runtime: crate::runtime::Runtime,
}

impl Engine {
    pub fn new(db_path: &Path, worktree_root: PathBuf, config: HelmConfig) -> Result<Self, CoreError> {
        Ok(Engine {
            store: Store::open(db_path)?,
            bus: EventBus::new(),
            worktrees: WorktreeManager::new(worktree_root),
            emit_lock: std::sync::Mutex::new(()),
            config,
            runtime: crate::runtime::Runtime::new(),
        })
    }
```
(Adjust `use` lines: `use crate::{checkpoint, CoreError, EventBus, HelmConfig, Store, WorktreeManager};` and `use helm_protocol::{AdapterMode, Checkpoint, EventEnvelope, Project, Session, SessionEvent, SessionState, UsageSummary, Workspace, WorkspaceStatus};`.)

Lifecycle methods (add to `impl Engine`):
```rust
    pub async fn start_session(self: &std::sync::Arc<Self>, workspace_id: i64, agent: &str) -> Result<Session, CoreError> {
        let def = self
            .config
            .agent(agent)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("agent {agent}")))?;
        if def.adapter != AdapterMode::Pty {
            return Err(CoreError::Setup(format!(
                "structured adapters land in Plan 3; configure '{agent}' as pty"
            )));
        }
        let workspace = self.store.get_workspace(workspace_id)?;
        let session = self.store.create_session(workspace_id, agent, def.adapter)?;

        // Subscribe BEFORE spawning so the watcher can never miss a terminal
        // Status event from a process that exits instantly.
        let mut rx = self.subscribe();

        let tx = crate::adapters::pty::spawn(
            self.clone(),
            session.id,
            std::path::PathBuf::from(&workspace.worktree_path),
            def.command,
            def.args,
        )?;
        self.runtime.register(session.id, tx).await;
        self.store.set_session_state(session.id, SessionState::Running)?;

        // Watcher: upgrade Errored -> Interrupted when the exit was user-requested,
        // and clean up the runtime handle on any terminal state.
        let engine = self.clone();
        let sid = session.id;
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(env) if env.session_id == sid => {
                        if let SessionEvent::Status { state } = env.event {
                            match state {
                                SessionState::Errored => {
                                    if engine.runtime.was_interrupted(sid).await {
                                        let _ = engine.emit(sid, SessionEvent::Status { state: SessionState::Interrupted });
                                        let _ = engine.store.set_session_state(sid, SessionState::Interrupted);
                                    }
                                    engine.runtime.remove(sid).await;
                                    break;
                                }
                                SessionState::Done | SessionState::Interrupted => {
                                    engine.runtime.remove(sid).await;
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        Ok(session)
    }

    pub async fn send_to_session(&self, session_id: i64, text: &str) -> Result<(), CoreError> {
        let tx = self
            .runtime
            .sender_for(session_id)
            .await
            .ok_or_else(|| CoreError::NotFound(format!("running session {session_id}")))?;
        // Checkpoint before every turn — agent-agnostic safety net.
        let session = self.store.get_session(session_id)?;
        let workspace = self.store.get_workspace(session.workspace_id)?;
        let sha = checkpoint::snapshot(Path::new(&workspace.worktree_path)).await?;
        self.store.create_checkpoint(workspace.id, &sha, "before turn")?;

        tx.send(crate::adapters::AdapterMsg::Write(format!("{text}\n")))
            .map_err(|_| CoreError::NotFound(format!("running session {session_id}")))?;
        Ok(())
    }

    pub async fn interrupt_session(&self, session_id: i64) -> Result<(), CoreError> {
        let tx = self
            .runtime
            .sender_for(session_id)
            .await
            .ok_or_else(|| CoreError::NotFound(format!("running session {session_id}")))?;
        self.runtime.mark_interrupted(session_id).await;
        tx.send(crate::adapters::AdapterMsg::Interrupt)
            .map_err(|_| CoreError::NotFound(format!("running session {session_id}")))?;
        Ok(())
    }

    pub async fn checkpoints(&self, workspace_id: i64) -> Result<Vec<Checkpoint>, CoreError> {
        self.store.list_checkpoints(workspace_id)
    }

    pub async fn restore_checkpoint(&self, checkpoint_id: i64) -> Result<(), CoreError> {
        let cp = self.store.get_checkpoint(checkpoint_id)?;
        let workspace = self.store.get_workspace(cp.workspace_id)?;
        checkpoint::restore(Path::new(&workspace.worktree_path), &cp.sha).await
    }

    pub async fn usage(&self, workspace_id: Option<i64>) -> Result<UsageSummary, CoreError> {
        self.store.usage_summary(workspace_id)
    }
```

`send_to_session` needs a session lookup by id — add to `impl Store` in `crates/helm-core/src/store.rs`:
```rust
    pub fn get_session(&self, id: i64) -> Result<Session, CoreError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, workspace_id, agent, adapter, state, resume_token FROM sessions WHERE id = ?1",
            [id],
            row_to_session,
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::NotFound(format!("session {id}")),
            other => CoreError::Db(other),
        })
    }
```

Update `emit` for the usage hook:
```rust
    pub fn emit(&self, session_id: i64, event: SessionEvent) -> Result<EventEnvelope, CoreError> {
        let _guard = self.emit_lock.lock().unwrap();
        if let SessionEvent::Cost { model, input_tokens, output_tokens, cost_usd } = &event {
            self.store.insert_usage(session_id, model, *input_tokens as i64, *output_tokens as i64, *cost_usd)?;
        }
        let env = self.store.append_event(session_id, &event)?;
        self.bus.publish(env.clone());
        Ok(env)
    }
```

Update ALL existing `Engine::new` call sites (engine tests, pty tests, `crates/helmd/tests/rpc.rs`, `crates/helmd/src/main.rs`) to pass a config. In `main.rs` load it properly:
```rust
    let config = helm_core::HelmConfig::load(&data_dir.join("config.toml"))?;
    let engine = Arc::new(helm_core::Engine::new(
        &data_dir.join("helm.db"),
        data_dir.join("worktrees"),
        config,
    )?);
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --workspace`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/
git commit -m "feat(core): add session runtime with lifecycle, checkpoints, usage hook"
```

---

### Task 8: helmd RPC — session lifecycle + checkpoints + usage

**Files:**
- Modify: `crates/helmd/src/server.rs`
- Test: `crates/helmd/tests/rpc.rs`

**Interfaces:**
- Consumes: `Engine::{start_session, send_to_session, interrupt_session, checkpoints, restore_checkpoint, usage}` (Task 7); RPC param helpers.
- Produces RPC methods:
  - `session.start` `{workspace_id, agent}` → `Session` (spawns the adapter)
  - `session.send` `{session_id, text}` → `null`
  - `session.interrupt` `{session_id}` → `null`
  - `checkpoint.list` `{workspace_id}` → `[Checkpoint]`
  - `checkpoint.restore` `{checkpoint_id}` → `null`
  - `usage.summary` `{workspace_id?}` → `UsageSummary` (optional int validated via `optional_field_i64`)

- [ ] **Step 1: Write failing integration test**

Append to `crates/helmd/tests/rpc.rs` (the `start_server` helper needs the engine built with a cat agent config — add a variant):
```rust
fn cat_config() -> helm_core::HelmConfig {
    helm_core::HelmConfig {
        agents: vec![helm_core::AgentDef {
            name: "cat".into(),
            command: "cat".into(),
            args: vec![],
            adapter: helm_protocol::AdapterMode::Pty,
        }],
    }
}

#[tokio::test]
async fn full_session_lifecycle_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), cat_config()).unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = call(&mut c, 1, "project.create", serde_json::json!({
        "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
    })).await;
    let pid = p.result.unwrap()["id"].as_i64().unwrap();
    let w = call(&mut c, 2, "workspace.create", serde_json::json!({"project_id": pid, "name": "s"})).await;
    let wid = w.result.unwrap()["id"].as_i64().unwrap();

    let s = call(&mut c, 3, "session.start", serde_json::json!({"workspace_id": wid, "agent": "cat"})).await;
    let sres = s.result.unwrap();
    assert_eq!(sres["agent"], "cat");
    let sid = sres["id"].as_i64().unwrap();

    let sent = call(&mut c, 4, "session.send", serde_json::json!({"session_id": sid, "text": "over-the-wire"})).await;
    assert!(sent.error.is_none());

    // send created a checkpoint
    let cps = call(&mut c, 5, "checkpoint.list", serde_json::json!({"workspace_id": wid})).await;
    assert_eq!(cps.result.unwrap().as_array().unwrap().len(), 1);

    // PTY echo eventually lands in the event log
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let evs = call(&mut c, 6, "session.events", serde_json::json!({"session_id": sid, "after_seq": 0})).await;
        let arr = evs.result.unwrap();
        let has_output = arr.as_array().unwrap().iter().any(|e| e["event"]["type"] == "pty_output");
        if has_output { break; }
        assert!(std::time::Instant::now() < deadline, "no pty output within 10s");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let intr = call(&mut c, 7, "session.interrupt", serde_json::json!({"session_id": sid})).await;
    assert!(intr.error.is_none());

    let usage = call(&mut c, 8, "usage.summary", serde_json::json!({})).await;
    assert_eq!(usage.result.unwrap()["input_tokens"], 0);

    let unknown_agent = call(&mut c, 9, "session.start", serde_json::json!({"workspace_id": wid, "agent": "ghost"})).await;
    assert_eq!(unknown_agent.error.unwrap().code, helm_protocol::ERR_ENGINE);
}

#[tokio::test]
async fn checkpoint_restore_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), cat_config()).unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = engine.create_project("demo", &repo.path().to_string_lossy(), "main", None).unwrap();
    let w = engine.create_workspace(p.id, "cr").await.unwrap();
    let wt = std::path::PathBuf::from(&w.worktree_path);
    let session = engine.start_session(w.id, "cat").await.unwrap();

    std::fs::write(wt.join("f.txt"), "keep me\n").unwrap();
    engine.send_to_session(session.id, "turn").await.unwrap();
    std::fs::write(wt.join("f.txt"), "broken\n").unwrap();

    let cps = call(&mut c, 1, "checkpoint.list", serde_json::json!({"workspace_id": w.id})).await;
    let cp_id = cps.result.unwrap().as_array().unwrap()[0]["id"].as_i64().unwrap();
    let restored = call(&mut c, 2, "checkpoint.restore", serde_json::json!({"checkpoint_id": cp_id})).await;
    assert!(restored.error.is_none());
    assert_eq!(std::fs::read_to_string(wt.join("f.txt")).unwrap(), "keep me\n");
}
```

Note: `start_server` helper from Phase 1 builds its own engine without config — these tests build the engine inline instead (as shown). Also update `start_server` itself for the new `Engine::new` arity with `helm_core::HelmConfig::default()` if Task 7 didn't already.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helmd lifecycle`
Expected: FAIL — `session.start` returns -32601 (unknown method).

- [ ] **Step 3: Implement the dispatch arms**

Add to the `match req.method.as_str()` block in `dispatch` in `crates/helmd/src/server.rs`:
```rust
        "session.start" => {
            let session = engine
                .start_session(field_i64(p, "workspace_id")?, field_str(p, "agent")?)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(session).unwrap())
        }
        "session.send" => {
            engine
                .send_to_session(field_i64(p, "session_id")?, field_str(p, "text")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "session.interrupt" => {
            engine
                .interrupt_session(field_i64(p, "session_id")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "checkpoint.list" => {
            let list = engine.checkpoints(field_i64(p, "workspace_id")?).await.map_err(engine_err)?;
            Ok(serde_json::to_value(list).unwrap())
        }
        "checkpoint.restore" => {
            engine
                .restore_checkpoint(field_i64(p, "checkpoint_id")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "usage.summary" => {
            let wid = optional_field_i64(p, "workspace_id")?;
            let summary = engine.usage(wid).await.map_err(engine_err)?;
            Ok(serde_json::to_value(summary).unwrap())
        }
```
Note `dispatch` receives `engine: &Arc<Engine>` already — `start_session` takes `self: &Arc<Self>` so `engine.start_session(...)` works directly.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helmd && cargo test --workspace`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helmd/
git commit -m "feat(daemon): add session lifecycle, checkpoint, usage rpc methods"
```

---

### Task 9: Workspace check + README quickstart

**Files:**
- Create: `README.md`
- Modify: none

**Interfaces:**
- Consumes: everything.
- Produces: repo README with a working quickstart transcript.

- [ ] **Step 1: Full workspace verification**

Run: `cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace`
Expected: everything green. Fix anything that isn't before proceeding.

- [ ] **Step 2: Manual smoke — run a REAL interactive CLI through helmd**

```bash
HELM_DATA_DIR=$(mktemp -d) cargo run -p helmd &
sleep 1
SOCK=$HELM_DATA_DIR/helmd.sock  # (use the actual tmp path printed by the daemon)
```
Then over `nc -U $SOCK`: project.create (any small git repo), workspace.create, `session.start` with agent `claude` or `codex` if installed (they're PTY defaults) or a config-defined `cat`; `session.send` a line; `session.events` shows `pty_output`; `checkpoint.list` shows the before-turn snapshot. Capture the transcript for the README. Kill the daemon; verify socket cleanup.

- [ ] **Step 3: Write README.md**

```markdown
# Helm

Fast agentic IDE orchestrator. Run many AI coding agents (Claude Code, Codex, any CLI)
in parallel, each isolated in its own git worktree — with a persistent Rust daemon,
event-sourced sessions, automatic checkpoints, and cost tracking.

**Status:** pre-alpha. Engine + PTY sessions work; structured adapters and the
desktop app are in progress.

## Architecture

- `helm-protocol` — shared types: domain models, session events, ndjson RPC envelopes
- `helm-core` — engine: SQLite store, event bus, worktree manager, checkpoints, PTY adapter
- `helmd` — daemon: Unix-socket ndjson RPC server owning all sessions

## Quickstart

```bash
cargo run -p helmd &
nc -U ~/.helm/helmd.sock
{"id":1,"method":"project.create","params":{"name":"demo","repo_path":"/path/to/repo","base_branch":"main"}}
{"id":2,"method":"workspace.create","params":{"project_id":1,"name":"my-feature"}}
{"id":3,"method":"session.start","params":{"workspace_id":1,"agent":"claude"}}
{"id":4,"method":"session.send","params":{"session_id":1,"text":"hello"}}
{"id":5,"method":"session.events","params":{"session_id":1,"after_seq":0}}
```

Agents are defined in `~/.helm/config.toml`:

```toml
[[agents]]
name = "aider"
command = "aider"
args = ["--no-auto-commits"]
adapter = "pty"
```

Every `session.send` snapshots the worktree first (`checkpoint.list`,
`checkpoint.restore`) — one-click undo for anything an agent does.
```
(Replace the quickstart transcript with real captured values from Step 2 if they differ.)

- [ ] **Step 4: Commit**

```bash
git add README.md
git commit -m "docs: add readme with architecture and quickstart"
```

---

## Done means

- `cargo test --workspace` green; clippy warning-clean.
- Over one `nc` connection: start a `cat` (or real `claude`) PTY session in a fresh worktree, send it input, watch `pty_output` events stream back, interrupt it, list and restore a checkpoint, read a usage summary.
- The three Phase-1 deferred blockers are closed (emit ordering, forwarder cleanup, backpressure decision documented).
- Plan 3 (Claude stream-json + Codex structured adapters) plugs into `Runtime`/`Engine::emit` and the `Structured` arm of `start_session` without reworking anything here.
