use crate::{git, CoreError};
use std::path::Path;

/// Removes the temp index file on drop, so an early `?` return never leaks it.
struct TempIndexGuard<'a>(&'a str);

impl Drop for TempIndexGuard<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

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

    // `git add -A` recreates the file at this path; the guard deletes it on
    // every exit path (success or early `?`).
    let _index_guard = TempIndexGuard(&index_path);
    let env: &[(&str, &str)] = &[("GIT_INDEX_FILE", &index_path)];
    git::run_with_env(worktree, &["add", "-A"], env).await?;
    let tree = git::run_with_env(worktree, &["write-tree"], env).await?;
    let head = git::run(worktree, &["rev-parse", "HEAD"]).await?;
    let sha = git::run(
        worktree,
        &["commit-tree", &tree, "-p", &head, "-m", "helm checkpoint"],
    )
    .await?;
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
        &[
            "restore",
            "--source",
            sha,
            "--worktree",
            "--staged",
            "--",
            ".",
        ],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let status = crate::git::run(repo.path(), &["status", "--porcelain"])
            .await
            .unwrap();
        assert!(status.contains(" M a.txt"));
        assert!(status.contains("?? new.txt"));

        // Snapshot tree contains both files with snapshot content.
        let shown = crate::git::run(repo.path(), &["show", &format!("{sha}:new.txt")])
            .await
            .unwrap();
        assert_eq!(shown, "untracked");

        // Pinning ref exists.
        let refs = crate::git::run(repo.path(), &["for-each-ref", "refs/helm/checkpoints/"])
            .await
            .unwrap();
        assert!(refs.contains(&sha));
    }

    #[tokio::test]
    async fn restore_brings_back_snapshot_content() {
        let repo = temp_repo();
        std::fs::write(repo.path().join("a.txt"), "checkpoint state\n").unwrap();
        let sha = snapshot(repo.path()).await.unwrap();

        std::fs::write(repo.path().join("a.txt"), "agent broke this\n").unwrap();
        restore(repo.path(), &sha).await.unwrap();

        assert_eq!(
            std::fs::read_to_string(repo.path().join("a.txt")).unwrap(),
            "checkpoint state\n"
        );
    }
}
