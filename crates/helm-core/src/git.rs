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
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
