use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub repo_path: String,
    pub base_branch: String,
    pub setup_script: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceStatus {
    Active,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub branch: String,
    pub worktree_path: String,
    pub base_branch: String,
    pub status: WorkspaceStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterMode {
    Structured,
    Pty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Starting,
    Running,
    WaitingForInput,
    NeedsReview,
    Errored,
    Interrupted,
    Done,
}

impl SessionState {
    /// A terminal session has no live adapter and cannot accept input. This is
    /// the authoritative terminal set, mirrored by the composer's `ENDED` list
    /// and the daemon's startup orphan reconciliation.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            SessionState::Errored | SessionState::Interrupted | SessionState::Done
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: i64,
    pub workspace_id: i64,
    pub agent: String,
    pub adapter: AdapterMode,
    pub state: SessionState,
    pub resume_token: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub id: i64,
    pub workspace_id: i64,
    pub sha: String,
    pub reason: String,
    pub created_at: String,
}

/// A single changed file in a workspace, relative to its base branch. `kind` is
/// one of "modified" | "added" | "deleted" | "renamed" | "untracked". Counts are
/// the union of committed (base...HEAD) and uncommitted (vs HEAD) changes; for
/// untracked files `additions` is the file's line count and `deletions` is 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    pub kind: String,
}

/// A slash command or skill discoverable in the composer's autocomplete. `kind`
/// is one of "command" | "skill" | "builtin". `description` is a best-effort
/// parse of a `description:` field from the source file's YAML frontmatter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    pub kind: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    pub session_id: i64,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_round_trips_through_json() {
        let p = Project {
            id: 1,
            name: "helm".into(),
            repo_path: "/tmp/helm".into(),
            base_branch: "main".into(),
            setup_script: Some("npm install".into()),
        };
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn session_state_serializes_snake_case() {
        let json = serde_json::to_string(&SessionState::WaitingForInput).unwrap();
        assert_eq!(json, "\"waiting_for_input\"");
    }

    #[test]
    fn adapter_mode_serializes_snake_case() {
        assert_eq!(serde_json::to_string(&AdapterMode::Pty).unwrap(), "\"pty\"");
    }

    #[test]
    fn file_change_round_trips_through_json() {
        let fc = FileChange {
            path: "src/lib.rs".into(),
            additions: 12,
            deletions: 3,
            kind: "modified".into(),
        };
        let json = serde_json::to_string(&fc).unwrap();
        assert_eq!(serde_json::from_str::<FileChange>(&json).unwrap(), fc);
    }
}
