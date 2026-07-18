use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0} not found")]
    NotFound(String),
    #[error("git command failed: {0}")]
    Git(String),
    #[error("worktree has uncommitted changes: {0}")]
    DirtyWorktree(String),
    #[error("setup script failed: {0}")]
    Setup(String),
}
