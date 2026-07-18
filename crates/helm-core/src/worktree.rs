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
            add += parts
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            del += parts
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
        }
        for file in untracked.lines().filter(|l| !l.is_empty()) {
            if let Ok(content) = std::fs::read_to_string(worktree_path.join(file)) {
                add += content.lines().count() as u32;
            }
        }
        Ok((add, del))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Creates a real git repo with one commit on `main`.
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

    #[tokio::test]
    async fn create_makes_worktree_on_new_branch() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let mgr = WorktreeManager::new(root.path().to_path_buf());

        let wt = mgr
            .create(repo.path(), "main", "helm/feat-x")
            .await
            .unwrap();

        assert!(wt.join("README.md").exists());
        let branch = crate::git::run(&wt, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap();
        assert_eq!(branch, "helm/feat-x");
    }

    #[tokio::test]
    async fn create_fails_cleanly_for_missing_base() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let mgr = WorktreeManager::new(root.path().to_path_buf());
        let err = mgr
            .create(repo.path(), "no-such-branch", "helm/x")
            .await
            .unwrap_err();
        assert!(matches!(err, crate::CoreError::Git(_)));
    }

    async fn make_worktree(
        repo: &tempfile::TempDir,
        root: &tempfile::TempDir,
    ) -> (WorktreeManager, std::path::PathBuf) {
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
        crate::git::run(&wt, &["commit", "-m", "add a"])
            .await
            .unwrap();
        std::fs::write(wt.join("b.txt"), "three\n").unwrap(); // uncommitted, untracked

        let (add, del) = mgr.diff_stat(&wt, "main").await.unwrap();
        assert_eq!(add, 3); // two committed lines + one untracked line
        assert_eq!(del, 0);
    }
}
