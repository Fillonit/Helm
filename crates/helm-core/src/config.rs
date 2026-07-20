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
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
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
            models: Vec::new(),
            efforts: Vec::new(),
            default_model: None,
            default_effort: None,
        };
        // A "Terminal" tab is just `session.start(workspace, "shell")`; resolve
        // the user's login shell at config load, falling back to zsh on macOS.
        let shell = AgentDef {
            name: "shell".into(),
            command: std::env::var("SHELL").unwrap_or_else(|_| "zsh".into()),
            args: vec!["-l".into()],
            adapter: AdapterMode::Pty,
            models: Vec::new(),
            efforts: Vec::new(),
            default_model: None,
            default_effort: None,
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

    /// Resolve the model/effort options for an agent, filling curated
    /// defaults for any field the `AgentDef` leaves empty. Unknown/pty
    /// agents yield all-empty options. Dynamic per-agent discovery (e.g.
    /// Codex's on-disk model cache) is layered on in `Engine::agent_options`,
    /// which owns runtime I/O — this stays pure and deterministic.
    pub fn agent_options(&self, name: &str) -> AgentOptions {
        let fallback = curated(name);
        match self.agent(name) {
            Some(def) => AgentOptions {
                models: if def.models.is_empty() {
                    fallback.models
                } else {
                    def.models.clone()
                },
                efforts: if def.efforts.is_empty() {
                    fallback.efforts
                } else {
                    def.efforts.clone()
                },
                default_model: def.default_model.clone().or(fallback.default_model),
                default_effort: def.default_effort.clone().or(fallback.default_effort),
            },
            None => fallback,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentOptions {
    pub models: Vec<String>,
    pub efforts: Vec<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

/// Curated fallback options by agent name (used when config leaves a field empty).
fn curated(name: &str) -> AgentOptions {
    let s = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match name {
        "claude" => AgentOptions {
            // `opus[1m]` selects Opus with the 1M-context beta (Claude Code's
            // `[1m]` suffix convention). Overridable in config.toml if the token
            // ever changes.
            models: s(&["fable", "opus", "opus[1m]", "sonnet", "haiku"]),
            efforts: s(&["low", "medium", "high", "xhigh", "max"]),
            default_model: Some("fable".into()),
            default_effort: Some("high".into()),
        },
        "codex" => AgentOptions {
            models: s(&["gpt-5-codex", "gpt-5"]),
            efforts: s(&["low", "medium", "high"]),
            default_model: Some("gpt-5-codex".into()),
            default_effort: Some("medium".into()),
        },
        _ => AgentOptions {
            models: Vec::new(),
            efforts: Vec::new(),
            default_model: None,
            default_effort: None,
        },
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

    #[test]
    fn curated_options_when_config_silent() {
        let cfg = HelmConfig::default();
        let claude = cfg.agent_options("claude");
        assert_eq!(
            claude.models,
            vec!["fable", "opus", "opus[1m]", "sonnet", "haiku"]
        );
        assert_eq!(
            claude.efforts,
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(claude.default_model.as_deref(), Some("fable"));
        assert_eq!(claude.default_effort.as_deref(), Some("high"));
        let codex = cfg.agent_options("codex");
        assert_eq!(codex.models, vec!["gpt-5-codex", "gpt-5"]);
        assert_eq!(codex.default_effort.as_deref(), Some("medium"));
        // pty / unknown agents get no options
        assert!(cfg.agent_options("shell").models.is_empty());
        assert!(cfg.agent_options("nope").models.is_empty());
    }

    #[test]
    fn config_overrides_curated_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            r#"
[[agents]]
name = "claude"
command = "claude"
adapter = "structured"
models = ["opus", "sonnet"]
default_model = "opus"
default_effort = "max"
"#,
        )
        .unwrap();
        let cfg = HelmConfig::load(&path).unwrap();
        let o = cfg.agent_options("claude");
        assert_eq!(o.models, vec!["opus", "sonnet"]);
        assert_eq!(o.default_model.as_deref(), Some("opus"));
        assert_eq!(o.default_effort.as_deref(), Some("max"));
        // efforts not specified -> curated fallback
        assert_eq!(o.efforts, vec!["low", "medium", "high", "xhigh", "max"]);
    }
}
