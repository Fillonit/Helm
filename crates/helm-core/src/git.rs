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
        return Err(CoreError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    // Only trim the trailing newline git appends — leading whitespace is
    // significant (e.g. the status column in `status --porcelain`).
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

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
        return Err(CoreError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}
