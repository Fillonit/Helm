use crate::{git, CoreError};
use helm_protocol::FileChange;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct WorktreeManager {
    root: PathBuf,
}

/// Filesystem-safe slug for a project name: lowercase alphanumerics, other runs
/// collapsed to single dashes. Falls back to "project" if nothing survives.
fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in name.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let slug = out.trim_matches('-').to_string();
    if slug.is_empty() {
        "project".into()
    } else {
        slug
    }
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
        project: &str,
    ) -> Result<PathBuf, CoreError> {
        std::fs::create_dir_all(&self.root)
            .map_err(|e| CoreError::Git(format!("cannot create worktree root: {e}")))?;
        // Prefix the project so the dir is `<project>-<branch>` — this names the
        // owning project and keeps same-named workspaces from different projects
        // from colliding under the shared worktree root.
        let dir_name = format!("{}-{}", slugify(project), branch.replace('/', "-"));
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

    /// Remove a worktree even if it has uncommitted or untracked changes.
    /// Used by archive, a user-confirmed destructive action: the branch and its
    /// commits survive, but the worktree (and any uncommitted work) is discarded.
    pub async fn remove_force(
        &self,
        repo_path: &Path,
        worktree_path: &Path,
    ) -> Result<(), CoreError> {
        let wt_str = worktree_path.to_string_lossy();
        // Preferred path: git removes the registered worktree.
        if git::run(repo_path, &["worktree", "remove", "--force", &wt_str])
            .await
            .is_ok()
        {
            return Ok(());
        }
        // Git refused — most often because the worktree's admin link is stale,
        // so git no longer recognizes the path as a working tree ("… is not a
        // working tree"). Archive is user-confirmed and discards the worktree,
        // so reach the same end state directly: drop stale registrations, then
        // delete the leftover directory if it's still on disk. The fs delete is
        // guarded to our own worktree root so a bad path can't escape it.
        let _ = git::run(repo_path, &["worktree", "prune"]).await;
        // Guard the fs delete to our own worktree root. `starts_with` is lexical,
        // so a `..` component could still escape root — reject any such path
        // outright rather than risk deleting outside the root.
        let has_parent_ref = worktree_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        if !has_parent_ref && worktree_path.starts_with(&self.root) && worktree_path.exists() {
            std::fs::remove_dir_all(worktree_path)
                .map_err(|e| CoreError::Git(format!("cannot remove worktree dir: {e}")))?;
        }
        Ok(())
    }

    /// Unified diff for a single file: base branch → working tree (so it covers
    /// both committed and uncommitted changes, matching the changed-files list).
    /// Untracked files aren't known to git at `base`, so synthesize an
    /// all-additions diff from the file's current contents.
    pub async fn file_diff(
        &self,
        worktree_path: &Path,
        base_branch: &str,
        path: &str,
    ) -> Result<String, CoreError> {
        let diff = git::run(
            worktree_path,
            &["diff", "--no-color", base_branch, "--", path],
        )
        .await?;
        if !diff.trim().is_empty() {
            return Ok(diff);
        }
        // Empty diff vs base. Distinguish a tracked file that currently equals
        // base (e.g. committed then reverted) from a genuinely untracked new
        // file — only the latter should be synthesized as all-additions.
        // `ls-files --error-unmatch` exits non-zero (→ Err) when the path isn't
        // tracked; Ok means git knows the path, so the empty diff is real.
        if git::run(worktree_path, &["ls-files", "--error-unmatch", "--", path])
            .await
            .is_ok()
        {
            return Ok(diff);
        }
        // Untracked new file: render its contents as additions; bail quietly for
        // binary/unreadable files.
        let Ok(content) = std::fs::read_to_string(worktree_path.join(path)) else {
            return Ok(String::new());
        };
        let n = content.lines().count();
        let mut out = format!("diff --git a/{path} b/{path}\nnew file\n@@ -0,0 +1,{n} @@\n");
        for line in content.lines() {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
        Ok(out)
    }

    /// Per-file changes for the review panel: the union of committed
    /// (`base...HEAD`), uncommitted (vs `HEAD`), and untracked files, merged per
    /// path with additions/deletions summed and ordered by path.
    ///
    /// `kind` is derived from `--name-status`; when a path appears in both the
    /// committed and uncommitted ranges with differing statuses the
    /// higher-precedence one wins (added > renamed > deleted > modified) — a
    /// best-effort net-vs-base label. Renames use the NEW path (parsed from the
    /// numstat/name-status rename descriptor, including `dir/{old => new}` form).
    pub async fn changed_files(
        &self,
        worktree_path: &Path,
        base_branch: &str,
    ) -> Result<Vec<FileChange>, CoreError> {
        let range = format!("{base_branch}...HEAD");
        let mut files: BTreeMap<String, FileChange> = BTreeMap::new();

        for diff_arg in [range.as_str(), "HEAD"] {
            // numstat: `<add>\t<del>\t<path>` (rename path may be `old => new`).
            let numstat = git::run(worktree_path, &["diff", "--numstat", diff_arg]).await?;
            for line in numstat.lines().filter(|l| !l.is_empty()) {
                let mut parts = line.splitn(3, '\t');
                let add = parts.next().and_then(|s| s.trim().parse::<u32>().ok());
                let del = parts.next().and_then(|s| s.trim().parse::<u32>().ok());
                let path = parts.next().map(rename_target).unwrap_or_default();
                if path.is_empty() {
                    continue;
                }
                let entry = files.entry(path.clone()).or_insert_with(|| FileChange {
                    path,
                    additions: 0,
                    deletions: 0,
                    kind: "modified".into(),
                });
                // Binary files report `-\t-`; treat unparsable counts as 0.
                entry.additions += add.unwrap_or(0);
                entry.deletions += del.unwrap_or(0);
            }

            // name-status: `M\tpath`, `A\tpath`, `D\tpath`, `R100\told\tnew`.
            let namestat = git::run(worktree_path, &["diff", "--name-status", diff_arg]).await?;
            for line in namestat.lines().filter(|l| !l.is_empty()) {
                let mut parts = line.split('\t');
                let status = parts.next().unwrap_or("");
                let (kind, path) = match status.chars().next() {
                    Some('A') => ("added", parts.next().unwrap_or("").to_string()),
                    Some('D') => ("deleted", parts.next().unwrap_or("").to_string()),
                    // rename/copy: `R100\told\tnew` — take the new (last) field.
                    Some('R') => ("renamed", parts.next_back().unwrap_or("").to_string()),
                    Some('C') => ("added", parts.next_back().unwrap_or("").to_string()),
                    _ => ("modified", parts.next().unwrap_or("").to_string()),
                };
                if path.is_empty() {
                    continue;
                }
                let entry = files.entry(path.clone()).or_insert_with(|| FileChange {
                    path,
                    additions: 0,
                    deletions: 0,
                    kind: kind.to_string(),
                });
                if kind_rank(kind) >= kind_rank(&entry.kind) {
                    entry.kind = kind.to_string();
                }
            }
        }

        // Untracked files: count their lines as additions, kind "untracked".
        let untracked = git::run(
            worktree_path,
            &["ls-files", "--others", "--exclude-standard"],
        )
        .await?;
        for file in untracked.lines().filter(|l| !l.is_empty()) {
            let additions = std::fs::read_to_string(worktree_path.join(file))
                .map(|c| c.lines().count() as u32)
                .unwrap_or(0);
            files.insert(
                file.to_string(),
                FileChange {
                    path: file.to_string(),
                    additions,
                    deletions: 0,
                    kind: "untracked".into(),
                },
            );
        }

        Ok(files.into_values().collect())
    }
}

/// Precedence for merging a path's `kind` across the committed and uncommitted
/// diff ranges. Higher wins.
fn kind_rank(kind: &str) -> u8 {
    match kind {
        "added" => 4,
        "renamed" => 3,
        "deleted" => 2,
        "modified" => 1,
        _ => 0,
    }
}

/// Extract the destination path from a git rename descriptor. Handles the plain
/// `old => new` form and the brace form `dir/{old => new}/file`; a normal path
/// passes through unchanged.
fn rename_target(raw: &str) -> String {
    if let (Some(open), Some(arrow)) = (raw.find('{'), raw.find(" => ")) {
        if arrow > open {
            if let Some(rel_close) = raw[arrow..].find('}') {
                let close = arrow + rel_close;
                let prefix = &raw[..open];
                let new_mid = &raw[arrow + 4..close];
                let suffix = &raw[close + 1..];
                return format!("{prefix}{new_mid}{suffix}");
            }
        }
    }
    if let Some(idx) = raw.find(" => ") {
        return raw[idx + 4..].to_string();
    }
    raw.to_string()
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
        // Extra base files so changed_files tests can exercise delete + rename.
        std::fs::write(dir.path().join("base.txt"), "base\n").unwrap();
        std::fs::write(dir.path().join("orig.txt"), "a\nb\n").unwrap();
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
            .create(repo.path(), "main", "helm/feat-x", "My Proj")
            .await
            .unwrap();

        assert!(wt.join("README.md").exists());
        // Dir is prefixed with the project slug: `<slug>-<branch-with-dashes>`.
        assert_eq!(wt.file_name().unwrap(), "my-proj-helm-feat-x");
        let branch = crate::git::run(&wt, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap();
        assert_eq!(branch, "helm/feat-x");
    }

    #[tokio::test]
    async fn remove_force_clears_worktree_git_refuses() {
        // A leftover worktree directory under our root that git does NOT track
        // (stale/unregistered) — `git worktree remove` fails with "is not a
        // working tree". remove_force must still reach the goal state.
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let mgr = WorktreeManager::new(root.path().to_path_buf());
        let orphan = root.path().join("helm-orphan");
        std::fs::create_dir_all(&orphan).unwrap();
        std::fs::write(orphan.join("work.txt"), "uncommitted\n").unwrap();

        // Sanity: plain git removal of this path fails.
        assert!(crate::git::run(
            repo.path(),
            &["worktree", "remove", "--force", &orphan.to_string_lossy()],
        )
        .await
        .is_err());

        // remove_force succeeds anyway and the directory is gone.
        mgr.remove_force(repo.path(), &orphan).await.unwrap();
        assert!(!orphan.exists());
    }

    #[tokio::test]
    async fn create_fails_cleanly_for_missing_base() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let mgr = WorktreeManager::new(root.path().to_path_buf());
        let err = mgr
            .create(repo.path(), "no-such-branch", "helm/x", "proj")
            .await
            .unwrap_err();
        assert!(matches!(err, crate::CoreError::Git(_)));
    }

    async fn make_worktree(
        repo: &tempfile::TempDir,
        root: &tempfile::TempDir,
    ) -> (WorktreeManager, std::path::PathBuf) {
        let mgr = WorktreeManager::new(root.path().to_path_buf());
        let wt = mgr
            .create(repo.path(), "main", "helm/t", "proj")
            .await
            .unwrap();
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
    async fn changed_files_reports_modified_added_deleted_untracked() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let (mgr, wt) = make_worktree(&repo, &root).await;

        // Committed: a brand-new file (+2).
        std::fs::write(wt.join("added.txt"), "x\ny\n").unwrap();
        crate::git::run(&wt, &["add", "added.txt"]).await.unwrap();
        crate::git::run(&wt, &["commit", "-m", "add added.txt"])
            .await
            .unwrap();
        // Uncommitted: modify a base file (+1), delete a base file (-1).
        std::fs::write(wt.join("README.md"), "# test\nmore\n").unwrap();
        std::fs::remove_file(wt.join("base.txt")).unwrap();
        // Untracked: a fresh file (+1).
        std::fs::write(wt.join("untracked.txt"), "u\n").unwrap();

        let files = mgr.changed_files(&wt, "main").await.unwrap();
        let by_path: std::collections::HashMap<_, _> =
            files.iter().map(|f| (f.path.as_str(), f)).collect();

        // Ordered by path.
        assert_eq!(
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            vec!["README.md", "added.txt", "base.txt", "untracked.txt"]
        );

        let readme = by_path["README.md"];
        assert_eq!(
            (readme.kind.as_str(), readme.additions, readme.deletions),
            ("modified", 1, 0)
        );
        let added = by_path["added.txt"];
        assert_eq!(
            (added.kind.as_str(), added.additions, added.deletions),
            ("added", 2, 0)
        );
        let deleted = by_path["base.txt"];
        assert_eq!(
            (deleted.kind.as_str(), deleted.additions, deleted.deletions),
            ("deleted", 0, 1)
        );
        let untracked = by_path["untracked.txt"];
        assert_eq!(
            (
                untracked.kind.as_str(),
                untracked.additions,
                untracked.deletions
            ),
            ("untracked", 1, 0)
        );
    }

    #[tokio::test]
    async fn file_diff_tracked_reverted_to_base_returns_empty() {
        // A tracked file that appears changed but whose working-tree contents
        // currently equal base (committed a change, then reverted it) yields an
        // empty `git diff` — it must NOT be synthesized as an all-additions file.
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let (mgr, wt) = make_worktree(&repo, &root).await;

        // Modify + commit README, then revert + commit so HEAD == base for it.
        std::fs::write(wt.join("README.md"), "# test\nchanged\n").unwrap();
        crate::git::run(&wt, &["commit", "-am", "change readme"])
            .await
            .unwrap();
        std::fs::write(wt.join("README.md"), "# test\n").unwrap();
        crate::git::run(&wt, &["commit", "-am", "revert readme"])
            .await
            .unwrap();

        let diff = mgr.file_diff(&wt, "main", "README.md").await.unwrap();
        assert!(
            diff.is_empty(),
            "tracked file equal to base must not synthesize a diff, got: {diff:?}"
        );
    }

    #[tokio::test]
    async fn file_diff_untracked_synthesizes_additions() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let (mgr, wt) = make_worktree(&repo, &root).await;

        std::fs::write(wt.join("fresh.txt"), "one\ntwo\n").unwrap();
        let diff = mgr.file_diff(&wt, "main", "fresh.txt").await.unwrap();

        assert!(
            diff.contains("new file"),
            "expected synthetic diff: {diff:?}"
        );
        assert!(diff.contains("+one"));
        assert!(diff.contains("+two"));
    }

    #[tokio::test]
    async fn changed_files_handles_committed_rename() {
        let repo = temp_repo();
        let root = tempfile::tempdir().unwrap();
        let (mgr, wt) = make_worktree(&repo, &root).await;

        // orig.txt exists at base; rename it and commit so base...HEAD reports R.
        crate::git::run(&wt, &["mv", "orig.txt", "renamed.txt"])
            .await
            .unwrap();
        crate::git::run(&wt, &["commit", "-m", "rename orig"])
            .await
            .unwrap();

        let files = mgr.changed_files(&wt, "main").await.unwrap();
        let renamed = files
            .iter()
            .find(|f| f.path == "renamed.txt")
            .expect("renamed.txt present under its new path");
        assert_eq!(renamed.kind, "renamed");
        // A pure rename has no content delta.
        assert_eq!((renamed.additions, renamed.deletions), (0, 0));
        assert!(!files.iter().any(|f| f.path == "orig.txt"));
    }
}
