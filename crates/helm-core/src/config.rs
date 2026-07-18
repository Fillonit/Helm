use crate::CoreError;
use helm_protocol::AdapterMode;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentDef {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub adapter: AdapterMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelmConfig {
    #[serde(default)]
    pub agents: Vec<AgentDef>,
}

impl Default for HelmConfig {
    fn default() -> Self {
        let builtin = |name: &str| AgentDef {
            name: name.into(),
            command: name.into(),
            args: Vec::new(),
            adapter: AdapterMode::Structured,
        };
        // A "Terminal" tab is just `session.start(workspace, "shell")`; resolve
        // the user's login shell at config load, falling back to zsh on macOS.
        let shell = AgentDef {
            name: "shell".into(),
            command: std::env::var("SHELL").unwrap_or_else(|_| "zsh".into()),
            args: vec!["-l".into()],
            adapter: AdapterMode::Pty,
        };
        HelmConfig {
            agents: vec![builtin("claude"), builtin("codex"), shell],
        }
    }
}

impl HelmConfig {
    /// Load from path; missing file -> defaults; user-named agents override
    /// same-named defaults, unnamed defaults are kept.
    pub fn load(path: &Path) -> Result<Self, CoreError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)
            .map_err(|e| CoreError::Setup(format!("cannot read config: {e}")))?;
        let parsed: HelmConfig = toml::from_str(&raw)
            .map_err(|e| CoreError::Setup(format!("invalid config.toml: {e}")))?;
        let mut merged = parsed;
        for default in Self::default().agents {
            if !merged.agents.iter().any(|a| a.name == default.name) {
                merged.agents.push(default);
            }
        }
        Ok(merged)
    }

    pub fn agent(&self, name: &str) -> Option<&AgentDef> {
        self.agents.iter().find(|a| a.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::AdapterMode;

    #[test]
    fn missing_file_yields_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = HelmConfig::load(&dir.path().join("nope.toml")).unwrap();
        assert!(cfg.agent("claude").is_some());
        assert!(cfg.agent("codex").is_some());
        assert_eq!(
            cfg.agent("claude").unwrap().adapter,
            AdapterMode::Structured
        );
        assert_eq!(cfg.agent("codex").unwrap().adapter, AdapterMode::Structured);

        let shell = cfg.agent("shell").expect("shell builtin present");
        assert_eq!(shell.adapter, AdapterMode::Pty);
        assert_eq!(shell.args, vec!["-l"]);
        assert!(!shell.command.is_empty());
    }

    #[test]
    fn custom_agents_parse_and_override_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            r#"
[[agents]]
name = "aider"
command = "aider"
args = ["--no-auto-commits"]
adapter = "pty"

[[agents]]
name = "claude"
command = "/opt/claude/bin/claude"
args = []
adapter = "pty"
"#,
        )
        .unwrap();
        let cfg = HelmConfig::load(&path).unwrap();
        let aider = cfg.agent("aider").unwrap();
        assert_eq!(aider.args, vec!["--no-auto-commits"]);
        assert_eq!(
            cfg.agent("claude").unwrap().command,
            "/opt/claude/bin/claude"
        );
        assert!(
            cfg.agent("codex").is_some(),
            "defaults not named in file remain"
        );
    }

    #[test]
    fn malformed_toml_is_setup_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "not [ valid").unwrap();
        assert!(matches!(
            HelmConfig::load(&path),
            Err(crate::CoreError::Setup(_))
        ));
    }
}
