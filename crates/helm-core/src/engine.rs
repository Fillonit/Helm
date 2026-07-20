use crate::{checkpoint, CoreError, EventBus, HelmConfig, Store, WorktreeManager};
use helm_protocol::{
    AdapterMode, Checkpoint, EventEnvelope, FileChange, Project, Session, SessionEvent,
    SessionState, SlashCommand, UsageSummary, Workspace, WorkspaceStatus,
};
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;

pub struct Engine {
    store: Store,
    bus: EventBus,
    worktrees: WorktreeManager,
    emit_lock: std::sync::Mutex<()>,
    config: HelmConfig,
    runtime: crate::runtime::Runtime,
}

impl Engine {
    pub fn new(
        db_path: &Path,
        worktree_root: PathBuf,
        config: HelmConfig,
    ) -> Result<Self, CoreError> {
        let store = Store::open(db_path)?;
        let engine = Engine {
            store,
            bus: EventBus::new(),
            worktrees: WorktreeManager::new(worktree_root),
            emit_lock: std::sync::Mutex::new(()),
            config,
            runtime: crate::runtime::Runtime::new(),
        };
        // A session whose latest status event is non-terminal has no live
        // adapter after a restart (the Runtime is in-memory and starts empty),
        // so it is an orphan. Reconcile each by *emitting* an Interrupted status
        // event rather than a bare column update: the UI derives session state
        // from the latest status event, so an unpersisted row update lets the
        // stale pre-restart status resurface — re-enabling the composer and
        // routing sends to a dead handle ("running session N not found"). Keying
        // off the event (not the row) also self-heals sessions a previous
        // column-only reconcile left diverging.
        for (id, state) in engine.store.latest_status_by_session()? {
            if !state.is_terminal() {
                engine.emit(
                    id,
                    SessionEvent::Status {
                        state: SessionState::Interrupted,
                    },
                )?;
            }
        }
        Ok(engine)
    }

    pub fn create_project(
        &self,
        name: &str,
        repo_path: &str,
        base_branch: &str,
        setup_script: Option<&str>,
    ) -> Result<Project, CoreError> {
        self.store
            .create_project(name, repo_path, base_branch, setup_script)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, CoreError> {
        self.store.list_projects()
    }

    pub fn update_project(
        &self,
        project_id: i64,
        name: &str,
        base_branch: &str,
        setup_script: Option<&str>,
    ) -> Result<Project, CoreError> {
        self.store
            .update_project(project_id, name, base_branch, setup_script)
    }

    /// Delete a project: tear down every workspace's live sessions and remove
    /// its Helm worktree, then delete all Helm records for the project. The
    /// source repository and its branches are left untouched.
    pub async fn delete_project(&self, project_id: i64) -> Result<(), CoreError> {
        let project = self.store.get_project(project_id)?;
        for w in self.store.list_workspaces(project_id)? {
            for s in self.store.list_sessions(w.id)? {
                if let Some(tx) = self.runtime.sender_for(s.id) {
                    let _ = tx.send(crate::adapters::AdapterMsg::Kill);
                }
                self.runtime.remove(s.id);
            }
            // Best-effort: force-remove handles dirty/stale/already-gone worktrees.
            let _ = self
                .worktrees
                .remove_force(Path::new(&project.repo_path), Path::new(&w.worktree_path))
                .await;
        }
        self.store.delete_project(project_id)
    }

    pub async fn create_workspace(
        &self,
        project_id: i64,
        name: &str,
        branch: &str,
        base_branch: &str,
    ) -> Result<Workspace, CoreError> {
        if name.trim().is_empty() {
            return Err(CoreError::Setup("workspace name cannot be empty".into()));
        }
        if branch.trim().is_empty() {
            return Err(CoreError::Setup("branch name cannot be empty".into()));
        }
        if base_branch.trim().is_empty() {
            return Err(CoreError::Setup("base branch cannot be empty".into()));
        }
        let project = self.store.get_project(project_id)?;
        let wt_path = self
            .worktrees
            .create(
                Path::new(&project.repo_path),
                base_branch,
                branch,
                &project.name,
            )
            .await?;
        let workspace = self.store.create_workspace(
            project_id,
            name,
            branch,
            &wt_path.to_string_lossy(),
            base_branch,
        )?;
        if let Some(script) = &project.setup_script {
            run_setup_script(&wt_path, script).await?;
        }
        Ok(workspace)
    }

    /// List the repo's local branch names for the base-branch picker. Reads
    /// `git branch` in the project's repo, returning sorted, unique, non-empty
    /// short names.
    pub async fn list_branches(&self, project_id: i64) -> Result<Vec<String>, CoreError> {
        let project = self.store.get_project(project_id)?;
        let out = crate::git::run(
            Path::new(&project.repo_path),
            &["branch", "--format=%(refname:short)"],
        )
        .await?;
        let mut branches: Vec<String> = out
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .collect();
        branches.sort();
        branches.dedup();
        Ok(branches)
    }

    pub fn list_workspaces(&self, project_id: i64) -> Result<Vec<Workspace>, CoreError> {
        self.store.list_workspaces(project_id)
    }

    pub async fn archive_workspace(&self, workspace_id: i64) -> Result<(), CoreError> {
        let workspace = self.store.get_workspace(workspace_id)?;
        let project = self.store.get_project(workspace.project_id)?;
        // The worktree is about to be discarded — stop any live adapters holding
        // it and mark the workspace's sessions interrupted.
        for s in self.store.list_sessions(workspace_id)? {
            if let Some(tx) = self.runtime.sender_for(s.id) {
                let _ = tx.send(crate::adapters::AdapterMsg::Kill);
            }
            self.runtime.remove(s.id);
        }
        self.store.interrupt_workspace_sessions(workspace_id)?;
        // Force-remove: archive is user-confirmed and its dialog states the
        // worktree is removed, so uncommitted/untracked changes are discarded.
        self.worktrees
            .remove_force(
                Path::new(&project.repo_path),
                Path::new(&workspace.worktree_path),
            )
            .await?;
        self.store
            .set_workspace_status(workspace_id, WorkspaceStatus::Archived)
    }

    pub async fn workspace_changed_files(
        &self,
        workspace_id: i64,
    ) -> Result<Vec<FileChange>, CoreError> {
        let workspace = self.store.get_workspace(workspace_id)?;
        self.worktrees
            .changed_files(Path::new(&workspace.worktree_path), &workspace.base_branch)
            .await
    }

    /// Unified diff for one changed file in a workspace (base → working tree).
    pub async fn file_diff(&self, workspace_id: i64, path: &str) -> Result<String, CoreError> {
        let workspace = self.store.get_workspace(workspace_id)?;
        self.worktrees
            .file_diff(
                Path::new(&workspace.worktree_path),
                &workspace.base_branch,
                path,
            )
            .await
    }

    /// Read a workspace file's contents for the in-app previewer. The path is
    /// treated as relative to the workspace worktree and validated defensively:
    /// absolute paths and any `..` component are rejected, and after joining and
    /// canonicalizing both the worktree root and the target, the target must
    /// still live inside the root (guards against traversal and symlink escape).
    /// Files larger than 1 MiB or that aren't valid UTF-8 are rejected so the
    /// previewer never has to render huge or binary blobs.
    pub async fn read_file(&self, workspace_id: i64, path: &str) -> Result<String, CoreError> {
        const MAX_BYTES: u64 = 1024 * 1024; // 1 MiB

        let workspace = self.store.get_workspace(workspace_id)?;
        let rel = Path::new(path);
        if rel.is_absolute() {
            return Err(CoreError::Setup(format!("refusing absolute path: {path}")));
        }
        if rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(CoreError::Setup(format!(
                "refusing path with `..` component: {path}"
            )));
        }

        let root = Path::new(&workspace.worktree_path);
        let target = root.join(rel);

        // Canonicalize both ends and confirm the target stays within the root.
        // Canonicalizing the target also resolves symlinks, so a link pointing
        // outside the worktree is caught here.
        let root_real = tokio::fs::canonicalize(root)
            .await
            .map_err(|e| CoreError::Setup(format!("cannot resolve worktree: {e}")))?;
        let target_real = tokio::fs::canonicalize(&target)
            .await
            .map_err(|_| CoreError::NotFound(format!("file {path}")))?;
        if !target_real.starts_with(&root_real) {
            return Err(CoreError::Setup(format!(
                "refusing path outside worktree: {path}"
            )));
        }

        let meta = tokio::fs::metadata(&target_real)
            .await
            .map_err(|_| CoreError::NotFound(format!("file {path}")))?;
        if !meta.is_file() {
            return Err(CoreError::Setup(format!("not a file: {path}")));
        }
        if meta.len() > MAX_BYTES {
            return Err(CoreError::Setup(format!(
                "file too large to preview (> 1 MiB): {path}"
            )));
        }

        let bytes = tokio::fs::read(&target_real)
            .await
            .map_err(|e| CoreError::Setup(format!("cannot read {path}: {e}")))?;
        String::from_utf8(bytes)
            .map_err(|_| CoreError::Setup(format!("cannot preview binary file: {path}")))
    }

    pub fn create_session(
        &self,
        workspace_id: i64,
        agent: &str,
        adapter: AdapterMode,
    ) -> Result<Session, CoreError> {
        self.store.get_workspace(workspace_id)?;
        // Thin helper for tests/callers that don't set model/effort; start_session is the model/effort-aware path.
        self.store
            .create_session(workspace_id, agent, adapter, None, None)
    }

    pub fn list_sessions(&self, workspace_id: i64) -> Result<Vec<Session>, CoreError> {
        self.store.list_sessions(workspace_id)
    }

    pub fn get_session(&self, session_id: i64) -> Result<Session, CoreError> {
        self.store.get_session(session_id)
    }

    /// Model/effort options for the picker. Codex models are discovered from
    /// its on-disk cache so the picker only offers models the account can
    /// actually use (a stale hardcoded name makes every turn fail on a ChatGPT
    /// account). A user who pinned Codex `models` in config.toml keeps their
    /// explicit list; discovered defaults stay unset so a session defers to the
    /// user's own `~/.codex/config.toml` model unless they choose one.
    pub fn agent_options(&self, agent: &str) -> crate::config::AgentOptions {
        let opts = self.config.agent_options(agent);
        if agent == "codex" {
            let user_pinned = self
                .config
                .agent("codex")
                .is_some_and(|d| !d.models.is_empty());
            if !user_pinned {
                if let Some(discovered) = crate::codex_models::discover() {
                    let def = self.config.agent("codex");
                    return crate::config::AgentOptions {
                        models: discovered.models,
                        efforts: discovered.efforts,
                        default_model: def.and_then(|d| d.default_model.clone()),
                        default_effort: def.and_then(|d| d.default_effort.clone()),
                    };
                }
            }
        }
        opts
    }

    /// The single write path for session events: persist, then broadcast.
    /// The lock makes persist+publish atomic so bus order always matches seq order.
    pub fn emit(&self, session_id: i64, event: SessionEvent) -> Result<EventEnvelope, CoreError> {
        let _guard = self.emit_lock.lock().unwrap();
        if let SessionEvent::Cost {
            model,
            input_tokens,
            output_tokens,
            cost_usd,
        } = &event
        {
            self.store.insert_usage(
                session_id,
                model,
                *input_tokens as i64,
                *output_tokens as i64,
                *cost_usd,
            )?;
        }
        // Status events are the source of truth for a session's state: keep the
        // session row in sync here so adapters only have to emit (they never
        // need a separate set_session_state), and the row can never diverge from
        // the event log the UI renders.
        if let SessionEvent::Status { state } = &event {
            self.store.set_session_state(session_id, *state)?;
        }
        let env = self.store.append_event(session_id, &event)?;
        self.bus.publish(env.clone());
        Ok(env)
    }

    pub fn events_since(
        &self,
        session_id: i64,
        after_seq: i64,
    ) -> Result<Vec<EventEnvelope>, CoreError> {
        self.store.events_since(session_id, after_seq)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.bus.subscribe()
    }

    pub fn set_session_state(
        &self,
        session_id: i64,
        state: helm_protocol::SessionState,
    ) -> Result<(), CoreError> {
        self.store.set_session_state(session_id, state)
    }

    pub fn set_session_resume_token(&self, session_id: i64, token: &str) -> Result<(), CoreError> {
        self.store.set_session_resume_token(session_id, token)
    }

    pub async fn start_session(
        self: &std::sync::Arc<Self>,
        workspace_id: i64,
        agent: &str,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<Session, CoreError> {
        let def = self
            .config
            .agent(agent)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("agent {agent}")))?;
        let workspace = self.store.get_workspace(workspace_id)?;
        let session = self.store.create_session(
            workspace_id,
            agent,
            def.adapter,
            model.as_deref(),
            effort.as_deref(),
        )?;

        // Cleanup is driven by the adapter pump (not a laggable bus watcher): the
        // pump invokes this closure exactly once when the child exits. It
        // decides the final state, records it, and releases the runtime handle.
        let on_exit = build_on_exit(self.clone(), session.id);
        let worktree_path = std::path::PathBuf::from(&workspace.worktree_path);
        let tx = match def.adapter {
            AdapterMode::Pty => crate::adapters::pty::spawn(
                self.clone(),
                session.id,
                worktree_path,
                def.command,
                def.args,
                on_exit,
            )?,
            AdapterMode::Structured => match def.name.as_str() {
                "claude" => crate::adapters::claude::spawn(
                    self.clone(),
                    session.id,
                    worktree_path,
                    def.command,
                    def.args,
                    session.resume_token.clone(),
                    model.clone(),
                    effort.clone(),
                    on_exit,
                )?,
                "codex" => crate::adapters::codex::spawn(
                    self.clone(),
                    session.id,
                    worktree_path,
                    def.command,
                    def.args,
                    session.resume_token.clone(),
                    model.clone(),
                    effort.clone(),
                    on_exit,
                )?,
                other => {
                    return Err(CoreError::Setup(format!(
                        "no structured adapter for '{other}'; set adapter = \"pty\""
                    )))
                }
            },
        };
        self.runtime.register(session.id, tx);
        // Do NOT force a state here: each adapter emits its own real initial
        // status synchronously during spawn (WaitingForInput for idle
        // structured agents, Running for a live PTY), and forcing Running would
        // wrongly freeze structured sessions as "working" with no way to type.

        Ok(session)
    }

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

    pub async fn send_to_session(&self, session_id: i64, text: &str) -> Result<(), CoreError> {
        let tx = self
            .runtime
            .sender_for(session_id)
            .ok_or_else(|| CoreError::NotFound(format!("running session {session_id}")))?;
        let session = self.store.get_session(session_id)?;
        let workspace = self.store.get_workspace(session.workspace_id)?;

        // Checkpoint before an agent turn — but ONLY for structured agents. A
        // PTY session's sends are raw terminal keystrokes, not turns; snapshotting
        // per keystroke would be absurd and would break typing. The snapshot is a
        // best-effort safety net: if git can't snapshot (e.g. a detached/broken
        // worktree), record a note in the transcript and still deliver the turn
        // rather than blocking the agent.
        if session.adapter == AdapterMode::Structured {
            match checkpoint::snapshot(Path::new(&workspace.worktree_path)).await {
                Ok(sha) => {
                    self.store
                        .create_checkpoint(workspace.id, &sha, "before turn")?;
                }
                Err(e) => {
                    let _ = self.emit(
                        session_id,
                        SessionEvent::Message {
                            role: "system".into(),
                            text: format!("checkpoint skipped: {e}"),
                        },
                    );
                }
            }
            // Record the user's prompt in the transcript. Structured adapters
            // only stream the agent's side of the conversation, so without this
            // the user never sees what they sent. Emitted before the Write so it
            // always precedes the turn's response events. PTY sessions are raw
            // keystrokes (not turns), so they're excluded — the terminal echoes
            // input itself.
            let _ = self.emit(
                session_id,
                SessionEvent::Message {
                    role: "user".into(),
                    text: text.to_string(),
                },
            );
        }

        // Send bytes verbatim for both adapters — newline ownership belongs to
        // callers. PTY line-sends (the Composer path) append "\n" client-side;
        // raw terminal keystrokes pass through untouched.
        tx.send(crate::adapters::AdapterMsg::Write(text.to_string()))
            .map_err(|_| CoreError::NotFound(format!("running session {session_id}")))?;
        Ok(())
    }

    /// Interrupt semantics by adapter:
    /// - pty: writes ctrl-C to the terminal; the child decides (may exit -> Interrupted).
    /// - claude (structured): kills the session process; session ends Interrupted.
    ///   (stream-json mode has no turn-abort control; restart the session to continue.)
    /// - codex (structured): kills only the current turn's child; session stays alive
    ///   and returns to WaitingForInput with a system message in the transcript.
    pub async fn interrupt_session(&self, session_id: i64) -> Result<(), CoreError> {
        let tx = self
            .runtime
            .sender_for(session_id)
            .ok_or_else(|| CoreError::NotFound(format!("running session {session_id}")))?;
        self.runtime.mark_interrupted(session_id);
        tx.send(crate::adapters::AdapterMsg::Interrupt)
            .map_err(|_| CoreError::NotFound(format!("running session {session_id}")))?;
        Ok(())
    }

    /// Close a session tab: kill its live process (if any), release the runtime
    /// handle, and delete the session with its events/usage from the store. Any
    /// late event the dying adapter emits fails harmlessly against the removed
    /// row (emits are best-effort).
    pub fn delete_session(&self, session_id: i64) -> Result<(), CoreError> {
        if let Some(tx) = self.runtime.sender_for(session_id) {
            let _ = tx.send(crate::adapters::AdapterMsg::Kill);
        }
        self.runtime.remove(session_id);
        self.store.delete_session(session_id)
    }

    /// Resize a live PTY session to match the frontend terminal viewport. A
    /// no-op for sessions without a live handle or for structured adapters
    /// (which ignore `Resize`), so it never errors on a missing/idle session.
    pub fn resize_session(&self, session_id: i64, cols: u16, rows: u16) -> Result<(), CoreError> {
        if let Some(tx) = self.runtime.sender_for(session_id) {
            let _ = tx.send(crate::adapters::AdapterMsg::Resize { cols, rows });
        }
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

    /// Discover the slash commands and skills available for a workspace, for the
    /// composer's autocomplete. Scans the workspace's worktree and the user's
    /// home directory for custom commands and skills, merged with a curated list
    /// of built-ins. Filesystem access is best-effort; missing dirs contribute
    /// nothing rather than failing the call.
    pub fn list_commands(&self, workspace_id: i64) -> Result<Vec<SlashCommand>, CoreError> {
        let workspace = self.store.get_workspace(workspace_id)?;
        let home = dirs::home_dir();
        Ok(crate::commands::scan(
            Path::new(&workspace.worktree_path),
            home.as_deref(),
        ))
    }
}

/// Build the one-shot exit handler an adapter pump invokes when the child
/// exits: it decides the final session state, records it, and releases the
/// runtime handle. Shared by every adapter arm so cleanup stays identical.
fn build_on_exit(engine: std::sync::Arc<Engine>, sid: i64) -> Box<dyn FnOnce(bool) + Send> {
    Box::new(move |success| {
        let state = if success {
            SessionState::Done
        } else if engine.runtime.was_interrupted(sid) {
            SessionState::Interrupted
        } else {
            SessionState::Errored
        };
        let _ = engine.emit(sid, SessionEvent::Status { state });
        let _ = engine.set_session_state(sid, state);
        engine.runtime.remove(sid);
    })
}

async fn run_setup_script(worktree: &Path, script: &str) -> Result<(), CoreError> {
    let out = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(worktree)
        .output()
        .await
        .map_err(|e| CoreError::Setup(format!("setup script: failed to spawn: {e}")))?;
    if !out.status.success() {
        return Err(CoreError::Setup(format!(
            "setup script: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command;

    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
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
        let engine = Engine::new(
            &dir.path().join("helm.db"),
            dir.path().join("worktrees"),
            crate::HelmConfig::default(),
        )
        .unwrap();
        (dir, engine)
    }

    fn temp_engine_with(config: crate::HelmConfig) -> (tempfile::TempDir, std::sync::Arc<Engine>) {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(
            &dir.path().join("helm.db"),
            dir.path().join("worktrees"),
            config,
        )
        .unwrap();
        (dir, std::sync::Arc::new(engine))
    }

    fn cat_config() -> crate::HelmConfig {
        crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "cat".into(),
                command: "cat".into(),
                args: vec![],
                adapter: AdapterMode::Pty,
                models: vec![],
                efforts: vec![],
                default_model: None,
                default_effort: None,
            }],
        }
    }

    #[tokio::test]
    async fn create_workspace_creates_worktree_and_runs_setup() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project(
                "p",
                &repo.path().to_string_lossy(),
                "main",
                Some("echo ran > setup-marker.txt"),
            )
            .unwrap();

        let w = engine
            .create_workspace(p.id, "feat-x", "helm/feat-x", "main")
            .await
            .unwrap();

        assert_eq!(w.branch, "helm/feat-x");
        let wt = std::path::Path::new(&w.worktree_path);
        assert!(wt.join("README.md").exists());
        assert!(wt.join("setup-marker.txt").exists());
    }

    #[tokio::test]
    async fn create_workspace_rejects_empty_name() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();

        let result = engine.create_workspace(p.id, "   ", "helm/x", "main").await;
        assert!(matches!(result, Err(CoreError::Setup(_))));
        // No worktree or row is created for an invalid name.
        assert_eq!(engine.list_workspaces(p.id).unwrap().len(), 0);
    }

    #[tokio::test]
    async fn create_workspace_reports_setup_failure_but_keeps_workspace() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", Some("exit 7"))
            .unwrap();

        let result = engine
            .create_workspace(p.id, "feat-fail", "helm/feat-fail", "main")
            .await;
        assert!(matches!(result, Err(CoreError::Setup(_))));

        // Documented semantics: the workspace row and worktree are still
        // created; the setup failure is reported but not rolled back.
        let workspaces = engine.list_workspaces(p.id).unwrap();
        assert_eq!(workspaces.len(), 1);
        assert!(std::path::Path::new(&workspaces[0].worktree_path).exists());
    }

    #[tokio::test]
    async fn emit_persists_and_broadcasts() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "a", "helm/a", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "claude-code", AdapterMode::Structured)
            .unwrap();

        let mut rx = engine.subscribe();
        let env = engine
            .emit(
                s.id,
                SessionEvent::Status {
                    state: SessionState::Running,
                },
            )
            .unwrap();

        assert_eq!(env.seq, 1);
        assert_eq!(rx.recv().await.unwrap(), env);
        assert_eq!(engine.events_since(s.id, 0).unwrap(), vec![env]);
    }

    /// A daemon restart must reconcile a non-terminal (orphaned) session by
    /// emitting a real `Interrupted` status event, not just updating the row.
    /// The UI derives session state from the event buffer's latest status, so
    /// without a persisted event the stale pre-restart status resurfaces, the
    /// composer stays enabled, and a send routes to a dead handle
    /// ("running session N not found").
    #[tokio::test]
    async fn restart_reconciles_orphan_with_persisted_interrupted_status() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("helm.db");
        let wt = dir.path().join("worktrees");

        // First run: create a session and drive it Running — persisting the
        // stale status the UI would otherwise resurrect after a restart.
        let sid = {
            let engine = Engine::new(&db, wt.clone(), crate::HelmConfig::default()).unwrap();
            let p = engine
                .create_project("p", &repo.path().to_string_lossy(), "main", None)
                .unwrap();
            let w = engine
                .create_workspace(p.id, "a", "helm/a", "main")
                .await
                .unwrap();
            let s = engine
                .create_session(w.id, "claude-code", AdapterMode::Structured)
                .unwrap();
            engine
                .emit(
                    s.id,
                    SessionEvent::Status {
                        state: SessionState::Running,
                    },
                )
                .unwrap();
            s.id
        };

        // Second run (restart): the orphan is reconciled and the event log
        // carries a trailing Interrupted status agreeing with the row.
        let engine = Engine::new(&db, wt, crate::HelmConfig::default()).unwrap();
        let last_status = engine
            .events_since(sid, 0)
            .unwrap()
            .iter()
            .rev()
            .find_map(|e| match &e.event {
                SessionEvent::Status { state } => Some(*state),
                _ => None,
            });
        assert_eq!(last_status, Some(SessionState::Interrupted));
        assert_eq!(
            engine.get_session(sid).unwrap().state,
            SessionState::Interrupted
        );
    }

    /// A Codex `models` list pinned in config.toml is authoritative — cache
    /// discovery is bypassed entirely, so this holds regardless of whether the
    /// machine has a `~/.codex/models_cache.json`.
    #[tokio::test]
    async fn codex_agent_options_respects_pinned_config_models() {
        let (_dir, engine) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "codex".into(),
                command: "codex".into(),
                args: vec![],
                adapter: AdapterMode::Structured,
                models: vec!["pinned-a".into(), "pinned-b".into()],
                efforts: vec![],
                default_model: Some("pinned-a".into()),
                default_effort: None,
            }],
        });
        let opts = engine.agent_options("codex");
        assert_eq!(opts.models, vec!["pinned-a", "pinned-b"]);
        assert_eq!(opts.default_model.as_deref(), Some("pinned-a"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_emits_broadcast_in_seq_order() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "c", "helm/c", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "claude-code", AdapterMode::Structured)
            .unwrap();

        let mut rx = engine.subscribe();
        let engine = std::sync::Arc::new(engine);
        let mut handles = Vec::new();
        for i in 0..50 {
            let e = engine.clone();
            let sid = s.id;
            handles.push(tokio::task::spawn_blocking(move || {
                e.emit(
                    sid,
                    SessionEvent::Message {
                        role: "assistant".into(),
                        text: format!("m{i}"),
                    },
                )
                .unwrap();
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

    #[tokio::test]
    async fn archive_force_removes_dirty_worktree() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "b", "helm/b", "main")
            .await
            .unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);

        // A dirty worktree (uncommitted/untracked changes) must still archive:
        // archive is user-confirmed and discards the worktree by contract.
        std::fs::write(wt.join("junk.txt"), "x").unwrap();
        engine.archive_workspace(w.id).await.unwrap();
        assert!(!wt.exists());
        assert_eq!(
            engine.list_workspaces(p.id).unwrap()[0].status,
            WorkspaceStatus::Archived
        );
    }

    #[tokio::test]
    async fn start_send_and_done_lifecycle_pty() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "life", "helm/life", "main")
            .await
            .unwrap();

        let session = engine.start_session(w.id, "cat", None, None).await.unwrap();
        assert_eq!(session.agent, "cat");

        engine
            .send_to_session(session.id, "ping-pong\n")
            .await
            .unwrap();
        // A PTY session's sends are raw terminal input, not agent turns, so they
        // must NOT create checkpoints (that is a structured-agent concern).
        assert_eq!(engine.checkpoints(w.id).await.unwrap().len(), 0);

        engine.send_to_session(session.id, "\u{4}").await.unwrap(); // EOF -> cat exits 0

        // wait for Done
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let evs = engine.events_since(session.id, 0).unwrap();
                if evs.iter().any(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::Done
                        }
                    )
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn unknown_agent_and_unknown_structured_name_error_cleanly() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "bad", "helm/bad", "main")
            .await
            .unwrap();
        assert!(matches!(
            engine.start_session(w.id, "nope", None, None).await,
            Err(CoreError::NotFound(_))
        ));

        let (_dir2, engine2) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "mystery".into(),
                command: "mystery".into(),
                args: vec![],
                adapter: AdapterMode::Structured,
                models: vec![],
                efforts: vec![],
                default_model: None,
                default_effort: None,
            }],
        });
        let p2 = engine2
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w2 = engine2
            .create_workspace(p2.id, "structured", "helm/structured", "main")
            .await
            .unwrap();
        assert!(matches!(
            engine2.start_session(w2.id, "mystery", None, None).await,
            Err(CoreError::Setup(_))
        ));
    }

    #[tokio::test]
    async fn start_session_routes_structured_claude_and_sends_raw_text() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        // Fake claude that records the raw stdin line it receives.
        // Output dir baked in — no env vars (parallel-test safety).
        let script = dir.path().join("fake-claude.sh");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
echo '{{"type":"system","subtype":"init","session_id":"sess-route-1","model":"m"}}'
while read -r line; do
  printf '%s' "$line" > "{out}/stdin-line.txt"
  echo '{{"type":"result","subtype":"success","result":"ok","total_cost_usd":0.001,"usage":{{"input_tokens":1,"output_tokens":1}},"session_id":"sess-route-1"}}'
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

        let (_edir, engine) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "claude".into(),
                command: script.to_string_lossy().to_string(),
                args: vec![],
                adapter: AdapterMode::Structured,
                models: vec![],
                efforts: vec![],
                default_model: None,
                default_effort: None,
            }],
        });
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "route", "helm/route", "main")
            .await
            .unwrap();
        let session = engine
            .start_session(w.id, "claude", None, None)
            .await
            .unwrap();

        engine
            .send_to_session(session.id, "raw text no newline")
            .await
            .unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let evs = engine.events_since(session.id, 0).unwrap();
                if evs.iter().any(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::WaitingForInput
                        }
                    ) && evs
                        .iter()
                        .any(|e| matches!(&e.event, SessionEvent::Cost { .. }))
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();

        // The adapter received ONE clean JSON line whose text is the raw string.
        let received = std::fs::read_to_string(dir.path().join("stdin-line.txt")).unwrap();
        let v: serde_json::Value = serde_json::from_str(received.trim()).unwrap();
        assert_eq!(v["message"]["content"][0]["text"], "raw text no newline");

        // The user's own prompt is recorded in the transcript so their side of
        // the conversation is visible (the adapter streams only the agent).
        let evs = engine.events_since(session.id, 0).unwrap();
        assert!(
            evs.iter().any(|e| matches!(
                &e.event,
                SessionEvent::Message { role, text }
                    if role == "user" && text == "raw text no newline"
            )),
            "expected a user message echo in the transcript"
        );

        // checkpoint still made before the turn
        assert_eq!(engine.checkpoints(w.id).await.unwrap().len(), 1);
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
                models: vec![],
                efforts: vec![],
                default_model: None,
                default_effort: None,
            }],
        });
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "intr", "helm/intr", "main")
            .await
            .unwrap();
        let session = engine
            .start_session(w.id, "sleeper", None, None)
            .await
            .unwrap();

        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        engine.interrupt_session(session.id).await.unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let evs = engine.events_since(session.id, 0).unwrap();
                if evs.iter().any(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::Interrupted
                        }
                    )
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn workspace_changed_files_lists_modified_and_untracked() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "changes", "helm/changes", "main")
            .await
            .unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);

        std::fs::write(wt.join("README.md"), "# test\nextra\n").unwrap();
        std::fs::write(wt.join("fresh.txt"), "new\n").unwrap();

        let files = engine.workspace_changed_files(w.id).await.unwrap();
        let kinds: std::collections::HashMap<_, _> = files
            .iter()
            .map(|f| (f.path.as_str(), f.kind.as_str()))
            .collect();
        assert_eq!(kinds.get("README.md"), Some(&"modified"));
        assert_eq!(kinds.get("fresh.txt"), Some(&"untracked"));
    }

    #[tokio::test]
    async fn cost_events_record_usage() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "usage", "helm/usage", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "cat", AdapterMode::Pty)
            .unwrap();

        engine
            .emit(
                s.id,
                SessionEvent::Cost {
                    model: "claude-fable-5".into(),
                    input_tokens: 100,
                    output_tokens: 40,
                    cost_usd: 0.12,
                },
            )
            .unwrap();

        let sum = engine.usage(Some(w.id)).await.unwrap();
        assert_eq!((sum.input_tokens, sum.output_tokens), (100, 40));
        assert!((sum.cost_usd - 0.12).abs() < 1e-9);
    }

    #[tokio::test]
    async fn restore_checkpoint_reverts_worktree_file() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        // A structured fake agent — only structured turns create checkpoints.
        let script = dir.path().join("fake-claude.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"s","model":"m"}'
while read -r _line; do
  echo '{"type":"result","subtype":"success","result":"ok","total_cost_usd":0.001,"usage":{"input_tokens":1,"output_tokens":1},"session_id":"s"}'
done
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let (_edir, engine) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "claude".into(),
                command: script.to_string_lossy().to_string(),
                args: vec![],
                adapter: AdapterMode::Structured,
                models: vec![],
                efforts: vec![],
                default_model: None,
                default_effort: None,
            }],
        });
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "restore", "helm/restore", "main")
            .await
            .unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);
        let session = engine
            .start_session(w.id, "claude", None, None)
            .await
            .unwrap();

        std::fs::write(wt.join("work.txt"), "good state\n").unwrap();
        engine.send_to_session(session.id, "turn1").await.unwrap(); // checkpoint captures good state

        // Wait for the checkpoint to land (snapshot is async within the turn).
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while engine.checkpoints(w.id).await.unwrap().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();

        std::fs::write(wt.join("work.txt"), "agent broke it\n").unwrap();
        let cp = &engine.checkpoints(w.id).await.unwrap()[0];
        engine.restore_checkpoint(cp.id).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(wt.join("work.txt")).unwrap(),
            "good state\n"
        );
    }

    #[tokio::test]
    async fn read_file_returns_contents_and_rejects_traversal_and_binary() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "read", "helm/read", "main")
            .await
            .unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);

        // A normal file returns its contents.
        assert_eq!(
            engine.read_file(w.id, "README.md").await.unwrap(),
            "# test\n"
        );

        // A `..` path is rejected before any read.
        assert!(matches!(
            engine.read_file(w.id, "../escape.txt").await,
            Err(CoreError::Setup(_))
        ));

        // An absolute path is rejected.
        assert!(matches!(
            engine.read_file(w.id, "/etc/passwd").await,
            Err(CoreError::Setup(_))
        ));

        // A binary (non-UTF-8) file cannot be previewed.
        std::fs::write(wt.join("blob.bin"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
        assert!(matches!(
            engine.read_file(w.id, "blob.bin").await,
            Err(CoreError::Setup(_))
        ));

        // A missing file is NotFound.
        assert!(matches!(
            engine.read_file(w.id, "nope.txt").await,
            Err(CoreError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn start_session_persists_model_effort_and_set_updates() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "mx", "helm/mx", "main")
            .await
            .unwrap();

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
}
