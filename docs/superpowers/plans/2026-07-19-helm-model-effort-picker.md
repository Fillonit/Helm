# Helm Model + Effort Picker Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Choose an agent's model and reasoning effort directly in the chat, changeable at any time — the change applies to the next turn (Codex passes new flags per turn; Claude transparently restarts its long-lived process with `--resume` so context survives).

**Architecture:** Model/effort are stored per session in SQLite. `session.start` accepts optional model/effort; a new `session.set_model` RPC changes them on a live session. The Codex adapter reads the session's current model/effort from the store on every turn and adds `-m <model> -c model_reasoning_effort=<effort>`. The Claude adapter adds `--model/--effort` at spawn and, on a change, restarts its child with `--resume <session_id>` before the next turn. Picker choices come from curated per-agent defaults, overridable in `~/.helm/config.toml`, served to the UI via a new `agent.options` RPC.

**Tech Stack:** Existing workspace — no new dependencies. (helm-protocol, helm-core, helmd, apps/desktop React/TS.)

## Verified CLI facts (from the installed CLIs, 2026-07-19)

- **Claude Code** (2.1.214): `--model <alias|full>` (aliases: `fable`, `opus`, `sonnet`, `haiku`), `--effort <low|medium|high|xhigh|max>`. Long-lived stream-json process; model/effort are set at launch — changing them requires respawn (context preserved via `--resume <session_id>`).
- **Codex** (0.144.4): `-m/--model <MODEL>`, reasoning effort via `-c model_reasoning_effort=<low|medium|high>`. Process-per-turn — new flags every turn, no restart needed.

## Global Constraints

- macOS only; Rust edition 2021; no new dependencies.
- Token-only colors in `.tsx` (any hex outside `tokens.css` is a review defect); components call the daemon only through `src/lib/client.ts` (the sole `invoke` site); TS `strict`, no `any`, explicit return types on exports.
- All session events flow through `Engine::emit`; adapters never touch Store/EventBus directly (they may call the Engine methods they're handed).
- `cargo fmt` + `cargo clippy --workspace -- -D warnings` clean per task; `pnpm test` + `pnpm build` green per task touching the frontend; Conventional Commits, subject < 72 chars; plain `git commit` (NEVER `--author`).
- Curated defaults (filled when config doesn't specify): claude → models `["fable","opus","sonnet","haiku"]`, efforts `["low","medium","high","xhigh","max"]`, default_model `"fable"`, default_effort `"high"`; codex → models `["gpt-5-codex","gpt-5"]`, efforts `["low","medium","high"]`, default_model `"gpt-5-codex"`, default_effort `"medium"`. Non-structured agents (pty) have empty options (no picker).
- A `None` model/effort means "don't pass the flag" — the CLI uses its own default. The picker always offers the curated list; the stored value may be null (agent default).

---

### Task 1: Config — agent options with curated defaults

**Files:**
- Modify: `crates/helm-core/src/config.rs`

**Interfaces:**
- Consumes: `AgentDef` (existing), `AdapterMode`.
- Produces:
  - `AgentDef` gains four fields: `#[serde(default)] pub models: Vec<String>`, `#[serde(default)] pub efforts: Vec<String>`, `#[serde(default)] pub default_model: Option<String>`, `#[serde(default)] pub default_effort: Option<String>`. (All existing `AgentDef` constructions in the codebase/tests must add these — defaults `Vec::new()` / `None`.)
  - `pub struct AgentOptions { pub models: Vec<String>, pub efforts: Vec<String>, pub default_model: Option<String>, pub default_effort: Option<String> }` (Debug, Clone, PartialEq, Serialize, Deserialize).
  - `HelmConfig::agent_options(&self, name: &str) -> AgentOptions` — returns the agent's configured options, filling the curated defaults (above) by name when the `AgentDef` leaves them empty. Unknown/pty agents → all-empty `AgentOptions`.

- [ ] **Step 1: Write failing tests**

Append inside `mod tests` in `crates/helm-core/src/config.rs`:
```rust
    #[test]
    fn curated_options_when_config_silent() {
        let cfg = HelmConfig::default();
        let claude = cfg.agent_options("claude");
        assert_eq!(claude.models, vec!["fable", "opus", "sonnet", "haiku"]);
        assert_eq!(claude.efforts, vec!["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(claude.default_model.as_deref(), Some("fable"));
        assert_eq!(claude.default_effort.as_deref(), Some("high"));
        let codex = cfg.agent_options("codex");
        assert_eq!(codex.models, vec!["gpt-5-codex", "gpt-5"]);
        assert_eq!(codex.default_effort.as_deref(), Some("medium"));
        // pty / unknown agents get no options
        assert!(cfg.agent_options("shell").models.is_empty());
        assert!(cfg.agent_options("nope").models.is_empty());
    }

    #[test]
    fn config_overrides_curated_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, r#"
[[agents]]
name = "claude"
command = "claude"
adapter = "structured"
models = ["opus", "sonnet"]
default_model = "opus"
default_effort = "max"
"#).unwrap();
        let cfg = HelmConfig::load(&path).unwrap();
        let o = cfg.agent_options("claude");
        assert_eq!(o.models, vec!["opus", "sonnet"]);
        assert_eq!(o.default_model.as_deref(), Some("opus"));
        assert_eq!(o.default_effort.as_deref(), Some("max"));
        // efforts not specified -> curated fallback
        assert_eq!(o.efforts, vec!["low", "medium", "high", "xhigh", "max"]);
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH"; cargo test -p helm-core config`
Expected: FAIL to compile — `agent_options` / `AgentOptions` / new `AgentDef` fields not defined.

- [ ] **Step 3: Implement**

In `crates/helm-core/src/config.rs`, extend `AgentDef`:
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentDef {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub adapter: AdapterMode,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
}
```
Add the options type + curated table + resolver:
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentOptions {
    pub models: Vec<String>,
    pub efforts: Vec<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

/// Curated fallback options by agent name (used when config leaves a field empty).
fn curated(name: &str) -> AgentOptions {
    let s = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match name {
        "claude" => AgentOptions {
            models: s(&["fable", "opus", "sonnet", "haiku"]),
            efforts: s(&["low", "medium", "high", "xhigh", "max"]),
            default_model: Some("fable".into()),
            default_effort: Some("high".into()),
        },
        "codex" => AgentOptions {
            models: s(&["gpt-5-codex", "gpt-5"]),
            efforts: s(&["low", "medium", "high"]),
            default_model: Some("gpt-5-codex".into()),
            default_effort: Some("medium".into()),
        },
        _ => AgentOptions {
            models: Vec::new(),
            efforts: Vec::new(),
            default_model: None,
            default_effort: None,
        },
    }
}

impl HelmConfig {
    pub fn agent_options(&self, name: &str) -> AgentOptions {
        let fallback = curated(name);
        match self.agent(name) {
            Some(def) => AgentOptions {
                models: if def.models.is_empty() { fallback.models } else { def.models.clone() },
                efforts: if def.efforts.is_empty() { fallback.efforts } else { def.efforts.clone() },
                default_model: def.default_model.clone().or(fallback.default_model),
                default_effort: def.default_effort.clone().or(fallback.default_effort),
            },
            None => fallback,
        }
    }
}
```
Then fix every `AgentDef { .. }` construction in the workspace to include the four new fields (`models: vec![], efforts: vec![], default_model: None, default_effort: None`). Search: `rg "AgentDef \{" crates apps` — the builtin defaults in `HelmConfig::default()` and all test constructions across `config.rs`, `engine.rs`, `claude.rs`, `codex.rs`, and `crates/helmd/tests/rpc.rs`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core config && cargo test --workspace`
Expected: config tests PASS; whole workspace compiles + passes (after fixing the `AgentDef` constructions).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add per-agent model/effort options with curated defaults"
```

---

### Task 2: Protocol + store — model/effort on sessions

**Files:**
- Modify: `crates/helm-protocol/src/domain.rs`, `crates/helm-core/src/store.rs`

**Interfaces:**
- Consumes: `Session` (existing), `AgentOptions` (Task 1) is NOT needed here.
- Produces:
  - `Session` gains `pub model: Option<String>` and `pub effort: Option<String>` (after `resume_token`). All `Session { .. }` constructions and `row_to_session` update.
  - Protocol mirror is TS-only (Task 6); Rust `Session` is the source.
  - Schema migration: `sessions` table gains `model TEXT` and `effort TEXT` (nullable). Because existing DBs already have the table, add an idempotent migration in `Store::open` AFTER the `CREATE TABLE IF NOT EXISTS` batch: for each of `model`, `effort`, run `ALTER TABLE sessions ADD COLUMN <col> TEXT` and ignore the "duplicate column name" error. (Also add the columns to the `CREATE TABLE sessions` in the `SCHEMA` const so fresh DBs have them directly.)
  - `Store::create_session(workspace_id, agent, adapter, model: Option<&str>, effort: Option<&str>) -> Result<Session>` (two new params; state starts Starting, resume_token None).
  - `Store::set_session_model_effort(id: i64, model: Option<&str>, effort: Option<&str>) -> Result<(), CoreError>`.

- [ ] **Step 1: Write failing tests**

Append inside `mod tests` in `crates/helm-core/src/store.rs`:
```rust
    #[test]
    fn session_carries_model_and_effort() {
        let (_dir, store) = temp_store();
        let pid = seeded(&store);
        let w = store
            .create_workspace(pid, "a", "helm/a", "/wt/a", "main")
            .unwrap();
        let s = store
            .create_session(w.id, "claude", AdapterMode::Structured, Some("opus"), Some("high"))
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
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core store`
Expected: FAIL — `create_session` arity wrong, `set_session_model_effort` / `Session.model` missing.

- [ ] **Step 3: Implement**

`crates/helm-protocol/src/domain.rs` — extend `Session`:
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: i64,
    pub workspace_id: i64,
    pub agent: String,
    pub adapter: AdapterMode,
    pub state: SessionState,
    pub resume_token: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}
```

`crates/helm-core/src/store.rs`:
- In the `SCHEMA` const `CREATE TABLE IF NOT EXISTS sessions (...)`, add `model TEXT, effort TEXT` columns.
- In `Store::open`, after `conn.execute_batch(SCHEMA)`, add the idempotent migration:
```rust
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
```
- Update `create_session` signature + INSERT to include model/effort; update the returned `Session` and every internal build.
- Update `row_to_session` to read columns 6/7 (`model`, `effort`) — extend the SELECT column lists in `list_sessions` and `get_session` to include `model, effort`.
- Add:
```rust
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
```
Fix all `Store::create_session(...)` callers (engine.rs `start_session` — Task 3 will set real values, but make it compile now by passing `None, None` there temporarily; and test callers) and all `Session { .. }` literals (add `model: None, effort: None`).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core store && cargo test -p helm-protocol && cargo test --workspace`
Expected: green (with temporary `None, None` at the engine call site).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-protocol/ crates/helm-core/
git commit -m "feat(core): persist model and effort per session with migration"
```

---

### Task 3: Engine — start/set model+effort, resolve defaults

**Files:**
- Modify: `crates/helm-core/src/engine.rs`

**Interfaces:**
- Consumes: `HelmConfig::agent_options` (Task 1), `Store::{create_session,set_session_model_effort,get_session}` (Task 2), adapter spawns (Tasks 4-5 will accept model/effort — this task passes them through).
- Produces:
  - `Engine::agent_options(&self, agent: &str) -> AgentOptions` (delegates to config).
  - `start_session(self: &Arc<Self>, workspace_id, agent, model: Option<String>, effort: Option<String>)` — NEW two params. Resolve: if `model`/`effort` is `None`, leave `None` (means agent default at the CLI); create the session with them; pass them to the adapter spawn (claude/codex spawn signatures gain `model`, `effort` — Tasks 4/5). Pty spawn ignores them.
  - `set_session_model_effort(&self, session_id, model: Option<String>, effort: Option<String>) -> Result<(), CoreError>` — persist to store; if the session has a live handle AND is a claude/structured session, send `AdapterMsg::SetModelEffort { model, effort }` (Task 4) so the next turn restarts with the new flags. Codex needs no signal (it reads the store each turn — Task 5). Emit a system `Message` noting the switch (e.g. `"model → sonnet, effort → low"`).

- [ ] **Step 1: Write failing test**

Append inside `mod tests` in `crates/helm-core/src/engine.rs`:
```rust
    #[tokio::test]
    async fn start_session_persists_model_effort_and_set_updates() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "mx").await.unwrap();

        // cat is pty; model/effort are still recorded on the session row.
        let s = engine
            .start_session(w.id, "cat", Some("m1".into()), Some("high".into()))
            .await
            .unwrap();
        assert_eq!(s.model.as_deref(), Some("m1"));
        assert_eq!(s.effort.as_deref(), Some("high"));

        engine
            .set_session_model_effort(s.id, Some("m2".into()), Some("low".into()))
            .await
            .unwrap();
        let got = engine.list_sessions(w.id).unwrap().remove(0);
        assert_eq!(got.model.as_deref(), Some("m2"));
        assert_eq!(got.effort.as_deref(), Some("low"));
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core engine`
Expected: FAIL — `start_session` arity, `set_session_model_effort` missing.

- [ ] **Step 3: Implement**

In `crates/helm-core/src/engine.rs`:
- Add delegate:
```rust
    pub fn agent_options(&self, agent: &str) -> crate::config::AgentOptions {
        self.config.agent_options(agent)
    }
```
- Change `start_session` signature to accept `model: Option<String>, effort: Option<String>`; pass them into `create_session(workspace_id, agent, def.adapter, model.as_deref(), effort.as_deref())`; thread `model.clone()` / `effort.clone()` into the `claude::spawn` and `codex::spawn` calls (new trailing params — Tasks 4/5). The pty arm ignores them.
- Add:
```rust
    pub async fn set_session_model_effort(
        &self,
        session_id: i64,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<(), CoreError> {
        self.store
            .set_session_model_effort(session_id, model.as_deref(), effort.as_deref())?;
        // Signal a live Claude session to restart with the new flags on its next
        // turn. Codex reads the store per turn, so it needs no signal.
        let session = self.store.get_session(session_id)?;
        if session.agent == "claude" {
            if let Some(tx) = self.runtime.sender_for(session_id) {
                let _ = tx.send(crate::adapters::AdapterMsg::SetModelEffort {
                    model: model.clone(),
                    effort: effort.clone(),
                });
            }
        }
        let m = model.as_deref().unwrap_or("default");
        let e = effort.as_deref().unwrap_or("default");
        let _ = self.emit(
            session_id,
            SessionEvent::Message {
                role: "system".into(),
                text: format!("model → {m}, effort → {e}"),
            },
        );
        Ok(())
    }
```
- Update the two engine-internal `start_session` callers in tests that pass no model/effort to `None, None`, and the routing/lifecycle tests accordingly.

**Compile-dependency work this task must include** (so the workspace stays green before Tasks 4/5 wire the behavior):
- Add the `AdapterMsg::SetModelEffort { model: Option<String>, effort: Option<String> }` variant to `crates/helm-core/src/adapters/mod.rs` now (Task 4 handles it in claude).
- Because that makes every `match msg { .. }` non-exhaustive, add a no-op arm `AdapterMsg::SetModelEffort { .. } => {}` to the `match` in `pty.rs`, `codex.rs`, AND `claude.rs` (Task 4 replaces claude's no-op with real handling; codex keeps the no-op — it reads the store per turn).
- Extend `claude::spawn` and `codex::spawn` signatures with `model: Option<String>, effort: Option<String>` inserted immediately before `on_exit`, unused for now (prefix `_` to avoid warnings, or thread through as dead args); Tasks 4/5 use them. `start_session` passes `model.clone()` / `effort.clone()` into both.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core engine && cargo test --workspace`
Expected: green — the workspace compiles with the stubbed spawn params + no-op `SetModelEffort` arms, and the new engine test passes.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): start and change session model/effort in the engine"
```

---

### Task 4: Claude adapter — flags at spawn + restart-with-resume on change

**Files:**
- Modify: `crates/helm-core/src/adapters/mod.rs`, `crates/helm-core/src/adapters/claude.rs`

**Interfaces:**
- Consumes: `AdapterMsg` (existing Write/Interrupt/Kill), `ClaudeParser`, `Engine::{emit,set_session_resume_token,set_session_state}`.
- Produces:
  - `AdapterMsg` gains `SetModelEffort { model: Option<String>, effort: Option<String> }`.
  - `claude::spawn(engine, session_id, worktree, command, args, resume, model: Option<String>, effort: Option<String>, on_exit)` — the two new params sit before `on_exit`. Flags added at spawn: `--model <m>` and `--effort <e>` when set.
  - Mid-session change: `SetModelEffort` stores the new values as the adapter's current model/effort (does not restart immediately). On the NEXT `Write`, if model/effort changed since the running child launched, the adapter kills the child, respawns it with `--resume <latest_session_id> --model <m> --effort <e>`, then writes the turn to the new child. `latest_session_id` is the most recent `session_id` captured from the stream (the resume token); fall back to the `resume` arg, then to no `--resume`.

- [ ] **Step 1: Write failing test**

Add to `crates/helm-core/src/adapters/claude.rs` tests (reuse the file's fake-claude harness; the fake script must record argv per invocation to a numbered file so both launches can be inspected):
```rust
    #[tokio::test]
    async fn set_model_effort_restarts_with_resume_on_next_turn() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        // Fake claude: append argv (one line per launch) to launches.txt; emit
        // init (with a session id) + a result per stdin line.
        let script = dir.path().join("fake-claude.sh");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
echo "$@" >> "{out}/launches.txt"
echo '{{"type":"system","subtype":"init","session_id":"sess-A","model":"m"}}'
while read -r _line; do
  echo '{{"type":"result","subtype":"success","result":"ok","total_cost_usd":0.001,"usage":{{"input_tokens":1,"output_tokens":1}},"session_id":"sess-A"}}'
done
"#,
                out = dir.path().display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let dir2 = tempfile::tempdir().unwrap();
        let engine = std::sync::Arc::new(
            Engine::new(&dir2.path().join("db"), dir2.path().join("wt"), HelmConfig::default())
                .unwrap(),
        );
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "cl").await.unwrap();
        let s = engine
            .create_session(w.id, "claude", AdapterMode::Structured, Some("fable"), Some("high"))
            .unwrap();

        let (done_tx, _done_rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            None,
            Some("fable".into()),
            Some("high".into()),
            Box::new(move |ok| { let _ = done_tx.send(ok); }),
        )
        .unwrap();

        // First turn, then change model, then a second turn (triggers restart).
        tx.send(AdapterMsg::Write("t1".into())).unwrap();
        // wait for the first launch to be recorded
        wait_file_lines(dir.path().join("launches.txt"), 1).await;
        tx.send(AdapterMsg::SetModelEffort { model: Some("opus".into()), effort: Some("max".into()) }).unwrap();
        tx.send(AdapterMsg::Write("t2".into())).unwrap();
        wait_file_lines(dir.path().join("launches.txt"), 2).await;

        let launches = std::fs::read_to_string(dir.path().join("launches.txt")).unwrap();
        let lines: Vec<&str> = launches.lines().collect();
        assert_eq!(lines.len(), 2, "second turn must have restarted the child");
        assert!(lines[0].contains("--model fable") && lines[0].contains("--effort high"));
        assert!(!lines[0].contains("--resume"), "first launch is fresh");
        assert!(lines[1].contains("--model opus") && lines[1].contains("--effort max"));
        assert!(lines[1].contains("--resume sess-A"), "restart resumes prior session");

        tx.send(AdapterMsg::Kill).unwrap();
    }
```
Add a small test helper in the same `mod tests` (near the top) if not present:
```rust
    async fn wait_file_lines(path: std::path::PathBuf, n: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let count = std::fs::read_to_string(&path)
                    .map(|s| s.lines().count())
                    .unwrap_or(0);
                if count >= n {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("file line count not reached");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core adapters::claude`
Expected: FAIL — the restart-with-resume behavior isn't implemented yet (claude's `SetModelEffort` arm is still the Task-3 no-op and spawn ignores model/effort), so the second launch is never recorded / lacks the new flags.

- [ ] **Step 3: Implement**

The `AdapterMsg::SetModelEffort` variant and its no-op arms in pty/codex/claude were added in Task 3. This task gives claude's arm real behavior and wires the spawn params to flags.

In `crates/helm-core/src/adapters/claude.rs`:
- Add a private helper that builds args + spawns a child, returning the child + piped stdin + a `Lines` reader:
```rust
fn build_command(
    command: &str,
    worktree: &std::path::Path,
    extra_args: &[String],
    resume: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(command);
    cmd.args([
        "--print",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
    ]);
    if let Some(token) = resume {
        cmd.args(["--resume", token]);
    }
    if let Some(m) = model {
        cmd.args(["--model", m]);
    }
    if let Some(e) = effort {
        cmd.args(["--effort", e]);
    }
    cmd.args(extra_args)
        .current_dir(worktree)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    cmd
}
```
- Rework `spawn` so the task owns mutable `model`, `effort`, `latest_session`, and the current `child`/`stdin`/`lines`. Initial launch uses `build_command(..., resume.as_deref(), model.as_deref(), effort.as_deref())`. Keep the existing `WaitingForInput`-on-spawn emit + `set_session_state`.
- In the select loop:
  - `SetModelEffort { model: m, effort: e }` → update the task's `model`/`effort` vars, set a `dirty = true` flag. (Do not restart here.)
  - `Write(text)` → if `dirty`, restart: `let _ = child.start_kill();` await child exit, respawn via `build_command` with `resume = latest_session.as_deref()` (fall back to the original `resume`), reset the parser, emit a system `Message` "restarted with model …", clear `dirty`; then write the user line to the (possibly new) stdin.
  - stdout line handling unchanged: parse, emit events, capture `parsed.session_id` into `latest_session` + `set_session_resume_token`, on `turn_ended` emit WaitingForInput.
  - `Interrupt`/`Kill`/channel-close: unchanged (kill child, drain, `on_exit`). Keep the `channel_open` guard.
- Keep the exactly-once `on_exit` on final stdout EOF.

Implementer note: to keep the restart tractable, factor the "spawn a child and get (child, stdin, lines)" into the loop as reassignable `let mut child = ...; let mut stdin = ...; let mut lines = ...;` and on restart reassign all three. The reader is `BufReader::new(stdout).lines()`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core adapters::claude && cargo test -p helm-core`
Expected: the new test + existing claude tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): claude model/effort flags with resume-preserving restart"
```

---

### Task 5: Codex adapter — per-turn model/effort flags

**Files:**
- Modify: `crates/helm-core/src/adapters/codex.rs`

**Interfaces:**
- Consumes: `Engine::get_session` (add a public getter if absent — see below), `codex_parser`.
- Produces: `codex::spawn(engine, session_id, worktree, command, args, resume, model: Option<String>, effort: Option<String>, on_exit)` — new params before `on_exit`. On EACH turn's child launch, read the session's CURRENT model/effort from the store (so a mid-session `session.set_model` is picked up next turn) and add `-m <model>` and `-c model_reasoning_effort=<effort>` when set. The initial `model`/`effort` args seed the session row already (Task 3 stored them at create); reading per-turn keeps it live.

- [ ] **Step 1: Write failing test**

Add to `crates/helm-core/src/adapters/codex.rs` tests (extend the fake-codex harness to append argv per launch to `calls.log`, already present — assert the flags):
```rust
    #[tokio::test]
    async fn codex_turns_pass_current_model_and_effort() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let script = write_fake_codex(dir.path()); // existing helper: logs "$*" per call
        let dir2 = tempfile::tempdir().unwrap();
        let engine = std::sync::Arc::new(
            Engine::new(&dir2.path().join("db"), dir2.path().join("wt"), HelmConfig::default())
                .unwrap(),
        );
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "cx").await.unwrap();
        let s = engine
            .create_session(w.id, "codex", AdapterMode::Structured, Some("gpt-5-codex"), Some("low"))
            .unwrap();

        let (done_tx, _rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            None,
            Some("gpt-5-codex".into()),
            Some("low".into()),
            Box::new(move |ok| { let _ = done_tx.send(ok); }),
        )
        .unwrap();

        tx.send(AdapterMsg::Write("turn1".into())).unwrap();
        wait_file_lines(dir.path().join("calls.log"), 1).await;
        // change model/effort on the session, then a second turn
        engine
            .set_session_model_effort(s.id, Some("gpt-5".into()), Some("high".into()))
            .await
            .unwrap();
        // wait for turn 1 to finish (back to WaitingForInput) before turn 2
        wait_for(&engine, s.id, |evs| {
            evs.iter().filter(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::WaitingForInput })).count() >= 2
        }).await;
        tx.send(AdapterMsg::Write("turn2".into())).unwrap();
        wait_file_lines(dir.path().join("calls.log"), 2).await;

        let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert!(lines[0].contains("-m gpt-5-codex") && lines[0].contains("model_reasoning_effort=low"));
        assert!(lines[1].contains("-m gpt-5") && lines[1].contains("model_reasoning_effort=high"));

        tx.send(AdapterMsg::Kill).unwrap();
    }
```
(Reuse the `wait_file_lines` and `wait_for` helpers already in the codex test module; if `wait_file_lines` isn't present, add the same helper as in Task 4.)

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core adapters::codex`
Expected: FAIL — spawn arity / flags not applied.

- [ ] **Step 3: Implement**

- In `crates/helm-core/src/engine.rs`, ensure a public `get_session` exists:
```rust
    pub fn get_session(&self, session_id: i64) -> Result<Session, CoreError> {
        self.store.get_session(session_id)
    }
```
(If already present, skip.)
- In `crates/helm-core/src/adapters/codex.rs` `spawn`: accept `_model`/`_effort` (the seed values are already on the session row from Task 3; per-turn read is authoritative). Inside the per-turn `Write` handling, before building the `exec` command, fetch the live values:
```rust
            let (model, effort) = match engine.get_session(session_id) {
                Ok(s) => (s.model, s.effort),
                Err(_) => (None, None),
            };
```
Then when building the command args, after the `exec`/`exec resume` + `--json` + `extra_args` + prompt, add:
```rust
            if let Some(m) = &model {
                cmd.args(["-m", m]);
            }
            if let Some(e) = &effort {
                cmd.args(["-c", &format!("model_reasoning_effort={e}")]);
            }
```
(Place the flags before the positional prompt arg if codex requires flags first; codex accepts them before the prompt — put `-m`/`-c` right after the subcommand args and before `.arg(&text)`.)

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core adapters::codex && cargo test --workspace`
Expected: green.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): codex passes current model/effort flags per turn"
```

---

### Task 6: helmd RPC — agent.options, session.start/set params

**Files:**
- Modify: `crates/helmd/src/server.rs`
- Test: `crates/helmd/tests/rpc.rs`

**Interfaces:**
- Consumes: `Engine::{agent_options, start_session, set_session_model_effort}`.
- Produces RPC methods:
  - `agent.options {agent}` → `AgentOptions` JSON.
  - `session.start {workspace_id, agent, model?, effort?}` — model/effort optional strings (present-but-non-string → -32602 via a new `optional_field_str` helper mirroring `optional_field_i64`; absent → None).
  - `session.set_model {session_id, model?, effort?}` → null.

- [ ] **Step 1: Write failing test**

Append to `crates/helmd/tests/rpc.rs`:
```rust
#[tokio::test]
async fn agent_options_and_set_model_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), cat_config())
            .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    // agent.options returns curated claude choices
    let opts = call(&mut c, 1, "agent.options", serde_json::json!({"agent": "claude"})).await;
    let o = opts.result.unwrap();
    assert!(o["models"].as_array().unwrap().iter().any(|m| m == "fable"));
    assert_eq!(o["default_effort"], "high");

    // start a cat (pty) session with explicit model/effort, then change it
    let p = engine.create_project("d", &repo.path().to_string_lossy(), "main", None).unwrap();
    let w = engine.create_workspace(p.id, "s").await.unwrap();
    let s = call(&mut c, 2, "session.start", serde_json::json!({
        "workspace_id": w.id, "agent": "cat", "model": "m1", "effort": "high"
    })).await;
    let sid = s.result.unwrap()["id"].as_i64().unwrap();

    let set = call(&mut c, 3, "session.set_model", serde_json::json!({
        "session_id": sid, "model": "m2", "effort": "low"
    })).await;
    assert!(set.error.is_none());

    let sessions = call(&mut c, 4, "session.list", serde_json::json!({"workspace_id": w.id})).await;
    let row = &sessions.result.unwrap().as_array().unwrap()[0];
    assert_eq!(row["model"], "m2");
    assert_eq!(row["effort"], "low");

    // bad param type -> -32602
    let bad = call(&mut c, 5, "session.start", serde_json::json!({
        "workspace_id": w.id, "agent": "cat", "model": 7
    })).await;
    assert_eq!(bad.error.unwrap().code, helm_protocol::ERR_INVALID_PARAMS);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helmd agent_options`
Expected: FAIL — methods return -32601 / unknown.

- [ ] **Step 3: Implement**

In `crates/helmd/src/server.rs`:
- Add helper near `optional_field_i64`:
```rust
fn optional_field_str(params: &Value, key: &str) -> Result<Option<String>, RpcError> {
    match &params[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(bad_params(&format!("`{key}` must be a string"))),
    }
}
```
- Update the `session.start` arm to read model/effort and pass them:
```rust
        "session.start" => {
            let model = optional_field_str(p, "model")?;
            let effort = optional_field_str(p, "effort")?;
            let session = engine
                .start_session(field_i64(p, "workspace_id")?, field_str(p, "agent")?, model, effort)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(session).unwrap())
        }
```
- Add arms:
```rust
        "agent.options" => {
            let opts = engine.agent_options(field_str(p, "agent")?);
            Ok(serde_json::to_value(opts).unwrap())
        }
        "session.set_model" => {
            let model = optional_field_str(p, "model")?;
            let effort = optional_field_str(p, "effort")?;
            engine
                .set_session_model_effort(field_i64(p, "session_id")?, model, effort)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helmd && cargo test --workspace && cargo clippy --workspace -- -D warnings`
Expected: green + clippy clean.

- [ ] **Step 5: Commit**

```bash
git add crates/helmd/
git commit -m "feat(daemon): add agent.options and session model/effort rpc"
```

---

### Task 7: UI — model + effort picker in the chat

**Files:**
- Create: `apps/desktop/src/components/ModelPicker.tsx`
- Modify: `apps/desktop/src/lib/protocol.ts`, `apps/desktop/src/lib/client.ts`, `apps/desktop/src/stores/sessions.ts`, `apps/desktop/src/components/WorkspaceView.tsx`

**Interfaces:**
- Consumes: `agent.options`, `session.start` (now with model/effort), `session.set_model`.
- Produces:
  - `protocol.ts`: `Session` gains `model: string | null; effort: string | null`. New `AgentOptions { models: string[]; efforts: string[]; default_model: string | null; default_effort: string | null }`.
  - `client.ts`: `agentOptions(agent: string): Promise<AgentOptions>`; `startSession(workspaceId, agent, model?, effort?)`; `setSessionModel(sessionId, model, effort): Promise<void>`.
  - `ModelPicker`: two compact dropdown buttons (model, effort) styled per the design system (h-7, `--surface`, hairline border, 12px, chevron; menu = raised popover, 150ms scale+fade, keyboard-navigable, focus-trapped like `Dialog`). Reuses the popover pattern from `SessionTabs`. Given `agent`, it fetches+caches `agentOptions`; when there are no models (pty agents), it renders nothing. Props: `{ agent, model, effort, onChange(model, effort), disabled? }`. Selecting "Default" sets the value to `null`.
  - Placement:
    - In `StartBlock`: below the agent radio, a `ModelPicker` seeded with the agent's `default_model/effort`; passed into `startSession(workspace.id, agent, model, effort)`.
    - In the running structured session header (WorkspaceView, next to the StatusDot): a `ModelPicker` bound to the active session's `model/effort`; on change → `setSessionModel(active.id, model, effort)` (daemon emits the switch note; store updates via the event/`setSessions`). Only shown for structured sessions (hidden for pty).
  - Store: `setSessions` already carries model/effort through (they're on `Session`); no reducer change needed beyond the type. Add nothing new unless required.

- [ ] **Step 1: Protocol + client + store type updates** — extend `Session` (model/effort), add `AgentOptions`; add the three client wrappers (only new `invoke` sites, in client.ts); update `startSession` signature (model/effort optional, appended to params only when provided).

- [ ] **Step 2: `ModelPicker` component** — implement per the Interfaces spec. Two dropdowns; "Default" as the first option in each (maps to `null`). Fetch `agentOptions(agent)` in an effect, cache in a module-level `Map<string, AgentOptions>` to avoid refetching per render. Token-only styling; `aria-label`s; keyboard support.

- [ ] **Step 3: Wire into StartBlock + header** — StartBlock holds `model`/`effort` state (seeded from fetched defaults) and passes them to `onStart`→`startAgent(agent, model, effort)`→`startSession`. WorkspaceView header renders `ModelPicker` for the active structured session; on change calls `setSessionModel` and optimistically updates the local session via `useSessions.getState().setSessions([{ ...active, model, effort }])` (daemon confirms via events).

- [ ] **Step 4: Verify** — `pnpm test && pnpm build` clean. Manual smoke against the real daemon + real claude/codex on the `helm-demo` project: start a claude session, change the model in the header, send a turn, confirm the switch note appears and the turn runs; start a codex session, change effort, send, confirm. Screenshot to `.superpowers/sdd/model-picker-smoke.png`.

- [ ] **Step 5: Commit**

```bash
git add apps/desktop/
git commit -m "feat(app): add in-chat model and effort picker"
```

---

### Task 8: Full verification + docs

- [ ] **Step 1** — `cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace` and `cd apps/desktop && pnpm test && pnpm build` all green.
- [ ] **Step 2** — README: under the desktop-app section, add a line: "Pick each agent's model and reasoning effort from the chat — change it anytime; Codex applies it on the next turn, Claude restarts with `--resume` so context is preserved. Defaults are curated per agent and overridable in `~/.helm/config.toml` (`models`, `efforts`, `default_model`, `default_effort` on an `[[agents]]` entry)."
- [ ] **Step 3** — Commit: `docs: document the model/effort picker`.

---

## Done means

- `cargo test --workspace`, clippy, `pnpm test`, `pnpm build` all green.
- In the app: starting a structured session shows a model + effort picker (curated choices); changing it mid-session posts a "model → …, effort → …" note and the next turn uses the new settings — Codex immediately per-turn, Claude via a transparent `--resume` restart. PTY sessions show no picker.
- Config `[[agents]]` entries can override `models`/`efforts`/`default_model`/`default_effort`; unset fields fall back to curated defaults.
