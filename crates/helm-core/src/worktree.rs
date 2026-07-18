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
}
