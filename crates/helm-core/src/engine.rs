use crate::{checkpoint, CoreError, EventBus, HelmConfig, Store, WorktreeManager};
use helm_protocol::{
    AdapterMode, Checkpoint, EventEnvelope, Project, Session, SessionEvent, SessionState,
    UsageSummary, Workspace, WorkspaceStatus,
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
        Ok(Engine {
            store: Store::open(db_path)?,
            bus: EventBus::new(),
            worktrees: WorktreeManager::new(worktree_root),
            emit_lock: std::sync::Mutex::new(()),
            config,
            runtime: crate::runtime::Runtime::new(),
        })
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

    pub async fn create_workspace(
        &self,
        project_id: i64,
        name: &str,
    ) -> Result<Workspace, CoreError> {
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
            .remove(
                Path::new(&project.repo_path),
                Path::new(&workspace.worktree_path),
            )
            .await?;
        self.store
            .set_workspace_status(workspace_id, WorkspaceStatus::Archived)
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

    pub async fn start_session(
        self: &std::sync::Arc<Self>,
        workspace_id: i64,
        agent: &str,
    ) -> Result<Session, CoreError> {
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
        let session = self
            .store
            .create_session(workspace_id, agent, def.adapter)?;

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
        self.store
            .set_session_state(session.id, SessionState::Running)?;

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
                                        let _ = engine.emit(
                                            sid,
                                            SessionEvent::Status {
                                                state: SessionState::Interrupted,
                                            },
                                        );
                                        let _ = engine
                                            .store
                                            .set_session_state(sid, SessionState::Interrupted);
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
        self.store
            .create_checkpoint(workspace.id, &sha, "before turn")?;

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
        return Err(CoreError::Setup(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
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

        let w = engine.create_workspace(p.id, "feat-x").await.unwrap();

        assert_eq!(w.branch, "helm/feat-x");
        let wt = std::path::Path::new(&w.worktree_path);
        assert!(wt.join("README.md").exists());
        assert!(wt.join("setup-marker.txt").exists());
    }

    #[tokio::test]
    async fn create_workspace_reports_setup_failure_but_keeps_workspace() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", Some("exit 7"))
            .unwrap();

        let result = engine.create_workspace(p.id, "feat-fail").await;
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
        let w = engine.create_workspace(p.id, "a").await.unwrap();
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_emits_broadcast_in_seq_order() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "c").await.unwrap();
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
    async fn archive_refuses_dirty_then_succeeds_when_clean() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine();
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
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

    #[tokio::test]
    async fn start_send_checkpoint_and_done_lifecycle() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "life").await.unwrap();

        let session = engine.start_session(w.id, "cat").await.unwrap();
        assert_eq!(session.agent, "cat");

        engine
            .send_to_session(session.id, "ping-pong")
            .await
            .unwrap();
        // send created a checkpoint
        let cps = engine.checkpoints(w.id).await.unwrap();
        assert_eq!(cps.len(), 1);
        assert_eq!(cps[0].reason, "before turn");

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
    async fn unknown_agent_is_not_found_and_structured_is_setup_error() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "bad").await.unwrap();
        assert!(matches!(
            engine.start_session(w.id, "nope").await,
            Err(CoreError::NotFound(_))
        ));

        let (_dir2, engine2) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "claude".into(),
                command: "claude".into(),
                args: vec![],
                adapter: AdapterMode::Structured,
            }],
        });
        let p2 = engine2
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w2 = engine2.create_workspace(p2.id, "structured").await.unwrap();
        assert!(matches!(
            engine2.start_session(w2.id, "claude").await,
            Err(CoreError::Setup(_))
        ));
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
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "intr").await.unwrap();
        let session = engine.start_session(w.id, "sleeper").await.unwrap();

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
    async fn cost_events_record_usage() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "usage").await.unwrap();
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
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "restore").await.unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);
        let session = engine.start_session(w.id, "cat").await.unwrap();

        std::fs::write(wt.join("work.txt"), "good state\n").unwrap();
        engine.send_to_session(session.id, "turn1").await.unwrap(); // checkpoint captures good state
        std::fs::write(wt.join("work.txt"), "agent broke it\n").unwrap();

        let cp = &engine.checkpoints(w.id).await.unwrap()[0];
        engine.restore_checkpoint(cp.id).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(wt.join("work.txt")).unwrap(),
            "good state\n"
        );
    }
}
