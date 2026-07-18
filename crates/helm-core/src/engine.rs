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
    emit_lock: std::sync::Mutex<()>,
}

impl Engine {
    pub fn new(db_path: &Path, worktree_root: PathBuf) -> Result<Self, CoreError> {
        Ok(Engine {
            store: Store::open(db_path)?,
            bus: EventBus::new(),
            worktrees: WorktreeManager::new(worktree_root),
            emit_lock: std::sync::Mutex::new(()),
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
        let engine =
            Engine::new(&dir.path().join("helm.db"), dir.path().join("worktrees")).unwrap();
        (dir, engine)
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
}
