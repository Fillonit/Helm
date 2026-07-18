# Helm Phase 3 — Structured Adapters Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** First-class structured integration for Claude Code and Codex: parse their JSON event streams into rich `SessionEvent`s (messages, tool calls/results, real costs), with resume tokens and turn-aware session states — the differentiator no PTY-wrapping competitor has.

**Architecture:** Two pure, fixture-tested parsers (`claude_parser`, `codex_parser`) translate CLI wire events into `SessionEvent`s. Two adapters drive the CLIs: Claude runs as ONE long-lived bidirectional process (`--print --input-format stream-json --output-format stream-json --verbose`), Codex runs one process per turn (`codex exec --json`, then `codex exec resume <thread_id> --json`). Both plug into the existing `Runtime`/`AdapterMsg`/`on_exit` machinery from Phase 2 unchanged. `Engine::start_session` routes `AdapterMode::Structured` by agent name. Tests never touch the real CLIs: parsers replay the committed fixtures; adapters are driven by fake shell scripts that speak the same wire format.

**Tech Stack:** Existing workspace only — no new dependencies (tokio::process, serde_json already present).

## Wire formats (captured 2026-07-18 from claude 2.1.214 and codex-cli 0.144.4 — real transcripts in `crates/helm-core/fixtures/`)

**Claude stream-json** (one JSON object per line on stdout):
- `{"type":"system","subtype":"init","session_id":"<uuid>","model":"claude-fable-5",...}` — first non-hook line; `session_id` is the resume token (`claude --resume <id>`)
- `{"type":"system","subtype":"hook_started"/"hook_response",...}` — hook noise, skip
- `{"type":"assistant","message":{"model":"...","content":[BLOCK,...],"usage":{"input_tokens":N,"output_tokens":N,...}},...}` where BLOCK is `{"type":"thinking","thinking":"..."}` | `{"type":"text","text":"..."}` | `{"type":"tool_use","id":"toolu_...","name":"Bash","input":{...}}`
- `{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_...","content":"fixture-test","is_error":false}]},...}` — `content` may be a STRING or an ARRAY of blocks
- `{"type":"rate_limit_event",...}` — skip
- `{"type":"result","subtype":"success","result":"...","total_cost_usd":0.353567,"usage":{"input_tokens":2,"output_tokens":17,...},"session_id":"<uuid>","num_turns":1,...}` — marks END OF TURN; carries authoritative cost
- Input (stdin, one per line): `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"..."}]}}`

**Codex exec --json** (one JSON object per line on stdout, process exits after the turn):
- `{"type":"thread.started","thread_id":"<uuid7>"}` — resume token (`codex exec resume <id> --json "..."`)
- `{"type":"turn.started"}`
- `{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"/bin/zsh -lc 'echo x'","aggregated_output":"","exit_code":null,"status":"in_progress"}}`
- `{"type":"item.completed","item":{"id":"item_0","type":"command_execution","command":"...","aggregated_output":"fixture-test\n","exit_code":0,"status":"completed"}}`
- `{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"done"}}`
- other item types (`reasoning`, `file_change`, `mcp_tool_call`, `web_search`, `todo_list`) — skip in v1
- `{"type":"turn.completed","usage":{"input_tokens":18255,"cached_input_tokens":4480,"output_tokens":119,"reasoning_output_tokens":112}}` — END OF TURN; no cost (subscription pricing)

## Global Constraints

- macOS only; Rust edition 2021; NO new dependencies.
- All session events flow through `Engine::emit`; adapters never touch Store/EventBus directly (same rule as Phase 2). Adapters may call `Engine::set_session_state` and the new `Engine::set_session_resume_token`.
- Parsers are PURE (no I/O, no engine): line in → events out. Unknown/malformed lines produce zero events, never errors or panics — the daemon must survive any garbage a CLI prints.
- Adapter integration tests use fake shell scripts speaking the wire formats above — NEVER the real `claude`/`codex` binaries. Parser tests replay the committed fixtures at `crates/helm-core/fixtures/*.jsonl`.
- Turn lifecycle: adapter emits `Status{Running}` + sets state on each user send; on turn end (`result` / `turn.completed` / `turn.failed`) emits `Status{WaitingForInput}` + sets state. Terminal states still flow through the Phase-2 `on_exit` closure (Done / Errored / Interrupted-upgrade).
- `cargo fmt` before every commit; `cargo clippy --workspace -- -D warnings` clean per task; Conventional Commits, subject < 72 chars; plain `git commit` (NEVER pass `--author`).
- Tests deterministic: temp dirs, throwaway git repos, timeout-guarded polling (10s / 50ms pattern from Phase 2).

---

### Task 1: Protocol — split ToolCall / ToolResult

**Files:**
- Modify: `crates/helm-protocol/src/events.rs`

**Interfaces:**
- Consumes: existing `SessionEvent`.
- Produces (breaking change, no external consumers yet — the UI doesn't exist and helmd just serializes):
  - `SessionEvent::ToolCall { id: String, name: String, input: serde_json::Value }` (the `output` field is REMOVED)
  - NEW `SessionEvent::ToolResult { id: String, output: String, is_error: bool }`
  - All other variants unchanged.

- [ ] **Step 1: Write/adjust the failing tests**

In `crates/helm-protocol/src/events.rs`, replace the existing `mod tests` with:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_event_is_internally_tagged() {
        let e = SessionEvent::Message { role: "assistant".into(), text: "hi".into() };
        let v: serde_json::Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "message");
        assert_eq!(v["role"], "assistant");
    }

    #[test]
    fn tool_call_and_result_round_trip() {
        let call = SessionEvent::ToolCall {
            id: "toolu_01".into(),
            name: "Bash".into(),
            input: serde_json::json!({"command": "echo hi"}),
        };
        let v = serde_json::to_value(&call).unwrap();
        assert_eq!(v["type"], "tool_call");
        assert_eq!(v["id"], "toolu_01");
        assert_eq!(serde_json::from_value::<SessionEvent>(v).unwrap(), call);

        let result = SessionEvent::ToolResult {
            id: "toolu_01".into(),
            output: "hi".into(),
            is_error: false,
        };
        let v = serde_json::to_value(&result).unwrap();
        assert_eq!(v["type"], "tool_result");
        assert_eq!(serde_json::from_value::<SessionEvent>(v).unwrap(), result);
    }

    #[test]
    fn envelope_round_trips() {
        let env = EventEnvelope {
            session_id: 7,
            seq: 42,
            event: SessionEvent::Status { state: crate::SessionState::Running },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert_eq!(serde_json::from_str::<EventEnvelope>(&json).unwrap(), env);
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-protocol`
Expected: FAIL to compile — `ToolCall` has no field `id`, `ToolResult` not defined.

- [ ] **Step 3: Implement**

In the `SessionEvent` enum in `crates/helm-protocol/src/events.rs`, replace the `ToolCall` variant and add `ToolResult`:
```rust
    ToolCall { id: String, name: String, input: serde_json::Value },
    ToolResult { id: String, output: String, is_error: bool },
```

- [ ] **Step 4: Fix fallout and run the workspace tests**

Run: `cargo test --workspace`
Expected: the only fallout is in test code that constructs `ToolCall` (search: `crates/helmd/tests/rpc.rs` and `crates/helm-core/src/store.rs` tests do NOT construct ToolCall; `crates/helm-protocol/src/rpc.rs` tests use Status only). If anything else constructs `ToolCall { name, input, output }`, update it to the new shape. All tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/
git commit -m "feat(protocol): split tool events into ToolCall and ToolResult"
```

---

### Task 2: Claude stream-json parser

**Files:**
- Create: `crates/helm-core/src/adapters/claude_parser.rs`
- Modify: `crates/helm-core/src/adapters/mod.rs`

**Interfaces:**
- Consumes: `SessionEvent` (Task 1 shapes), committed fixtures `crates/helm-core/fixtures/claude-simple.jsonl` and `claude-tool.jsonl`.
- Produces:
  ```rust
  pub struct ClaudeParser { /* private: model: Option<String> */ }
  pub struct ClaudeParsed {
      pub events: Vec<SessionEvent>,
      pub session_id: Option<String>, // present on init and result lines
      pub turn_ended: bool,           // true on any "result" line
  }
  impl ClaudeParser {
      pub fn new() -> Self;
      pub fn parse_line(&mut self, line: &str) -> ClaudeParsed;
  }
  ```
  Mapping (from the wire-format section): `system/init` → capture model + session_id, no events; `assistant` content blocks → `text` ⇒ `Message{role:"assistant"}`, `tool_use` ⇒ `ToolCall{id,name,input}`, `thinking` ⇒ skipped; `user` tool_result blocks ⇒ `ToolResult{id: tool_use_id, output: string-or-flattened-array, is_error}`; `result` ⇒ `Cost{model: captured-or-"", input_tokens, output_tokens, cost_usd: total_cost_usd}` (Cost only when `total_cost_usd` is present) + `turn_ended=true` + session_id; `rate_limit_event`, hooks, unknown types, malformed JSON ⇒ nothing.

- [ ] **Step 1: Write failing fixture-driven tests**

`crates/helm-core/src/adapters/claude_parser.rs` (tests at bottom):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::SessionEvent;

    fn parse_fixture(name: &str) -> (Vec<SessionEvent>, Option<String>, u32) {
        let path = format!("{}/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
        let mut parser = ClaudeParser::new();
        let (mut events, mut session_id, mut turns) = (Vec::new(), None, 0u32);
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let parsed = parser.parse_line(line);
            events.extend(parsed.events);
            if parsed.session_id.is_some() {
                session_id = parsed.session_id;
            }
            if parsed.turn_ended {
                turns += 1;
            }
        }
        (events, session_id, turns)
    }

    #[test]
    fn simple_fixture_yields_message_and_cost() {
        let (events, session_id, turns) = parse_fixture("claude-simple.jsonl");
        assert!(session_id.is_some());
        assert_eq!(turns, 1);
        assert!(events.iter().any(|e| matches!(e, SessionEvent::Message { role, text } if role == "assistant" && text == "hi")));
        let cost = events.iter().find_map(|e| match e {
            SessionEvent::Cost { model, cost_usd, output_tokens, .. } => Some((model.clone(), *cost_usd, *output_tokens)),
            _ => None,
        }).expect("cost event");
        assert_eq!(cost.0, "claude-fable-5");
        assert!(cost.1 > 0.0);
        assert!(cost.2 > 0);
    }

    #[test]
    fn tool_fixture_yields_call_result_pair_with_matching_ids() {
        let (events, _sid, _turns) = parse_fixture("claude-tool.jsonl");
        let call_id = events.iter().find_map(|e| match e {
            SessionEvent::ToolCall { id, name, input } => {
                assert_eq!(name, "Bash");
                assert_eq!(input["command"], "echo fixture-test");
                Some(id.clone())
            }
            _ => None,
        }).expect("tool call");
        let result = events.iter().find_map(|e| match e {
            SessionEvent::ToolResult { id, output, is_error } => Some((id.clone(), output.clone(), *is_error)),
            _ => None,
        }).expect("tool result");
        assert_eq!(result.0, call_id);
        assert_eq!(result.1, "fixture-test");
        assert!(!result.2);
        assert!(events.iter().any(|e| matches!(e, SessionEvent::Message { text, .. } if text == "done")));
    }

    #[test]
    fn garbage_and_unknown_lines_yield_nothing() {
        let mut p = ClaudeParser::new();
        assert!(p.parse_line("not json at all").events.is_empty());
        assert!(p.parse_line(r#"{"type":"rate_limit_event","rate_limit_info":{}}"#).events.is_empty());
        assert!(p.parse_line(r#"{"type":"system","subtype":"hook_started"}"#).events.is_empty());
        assert!(!p.parse_line("not json at all").turn_ended);
    }

    #[test]
    fn tool_result_array_content_is_flattened() {
        let mut p = ClaudeParser::new();
        let line = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"line1"},{"type":"text","text":"line2"}],"is_error":true}]}}"#;
        let parsed = p.parse_line(line);
        assert_eq!(parsed.events.len(), 1);
        match &parsed.events[0] {
            SessionEvent::ToolResult { id, output, is_error } => {
                assert_eq!(id, "t1");
                assert_eq!(output, "line1\nline2");
                assert!(*is_error);
            }
            other => panic!("expected tool result, got {other:?}"),
        }
    }
}
```

Add to `crates/helm-core/src/adapters/mod.rs`:
```rust
pub mod claude_parser;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core claude_parser`
Expected: FAIL to compile — `ClaudeParser` not defined.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-core/src/adapters/claude_parser.rs`:
```rust
use helm_protocol::SessionEvent;
use serde_json::Value;

/// Stateful parser for Claude Code's stream-json output.
/// Pure: no I/O. Unknown or malformed lines produce zero events.
pub struct ClaudeParser {
    model: Option<String>,
}

#[derive(Debug, Default)]
pub struct ClaudeParsed {
    pub events: Vec<SessionEvent>,
    pub session_id: Option<String>,
    pub turn_ended: bool,
}

impl ClaudeParser {
    pub fn new() -> Self {
        ClaudeParser { model: None }
    }

    pub fn parse_line(&mut self, line: &str) -> ClaudeParsed {
        let mut out = ClaudeParsed::default();
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return out;
        };
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => {
                self.model = v["model"].as_str().map(String::from);
                out.session_id = v["session_id"].as_str().map(String::from);
            }
            Some("assistant") => {
                for block in v["message"]["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => {
                            if let Some(text) = block["text"].as_str() {
                                out.events.push(SessionEvent::Message {
                                    role: "assistant".into(),
                                    text: text.into(),
                                });
                            }
                        }
                        Some("tool_use") => {
                            out.events.push(SessionEvent::ToolCall {
                                id: block["id"].as_str().unwrap_or_default().into(),
                                name: block["name"].as_str().unwrap_or_default().into(),
                                input: block["input"].clone(),
                            });
                        }
                        _ => {} // thinking, unknown
                    }
                }
            }
            Some("user") => {
                for block in v["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_result" {
                        out.events.push(SessionEvent::ToolResult {
                            id: block["tool_use_id"].as_str().unwrap_or_default().into(),
                            output: flatten_tool_result(&block["content"]),
                            is_error: block["is_error"].as_bool().unwrap_or(false),
                        });
                    }
                }
            }
            Some("result") => {
                out.turn_ended = true;
                out.session_id = v["session_id"].as_str().map(String::from);
                if let Some(cost_usd) = v["total_cost_usd"].as_f64() {
                    out.events.push(SessionEvent::Cost {
                        model: self.model.clone().unwrap_or_default(),
                        input_tokens: v["usage"]["input_tokens"].as_u64().unwrap_or(0),
                        output_tokens: v["usage"]["output_tokens"].as_u64().unwrap_or(0),
                        cost_usd,
                    });
                }
            }
            _ => {} // hooks, rate_limit_event, unknown
        }
        out
    }
}

impl Default for ClaudeParser {
    fn default() -> Self {
        Self::new()
    }
}

/// tool_result content is a plain string or an array of {type:"text",text} blocks.
fn flatten_tool_result(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core claude_parser`
Expected: 4 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add claude stream-json parser with fixture tests"
```

---

### Task 3: Codex exec --json parser

**Files:**
- Create: `crates/helm-core/src/adapters/codex_parser.rs`
- Modify: `crates/helm-core/src/adapters/mod.rs`

**Interfaces:**
- Consumes: `SessionEvent`, fixtures `codex-simple.jsonl` / `codex-tool.jsonl`.
- Produces (stateless — codex events are self-contained):
  ```rust
  pub struct CodexParsed {
      pub events: Vec<SessionEvent>,
      pub thread_id: Option<String>, // on thread.started
      pub turn_ended: bool,          // on turn.completed / turn.failed
  }
  pub fn parse_line(line: &str) -> CodexParsed;
  ```
  Mapping: `thread.started` → thread_id; `item.started` with `item.type=="command_execution"` → `ToolCall{id: item.id, name:"shell", input: {"command": item.command}}`; `item.completed` `command_execution` → `ToolResult{id, output: aggregated_output, is_error: exit_code != 0}`; `item.completed` `agent_message` → `Message{role:"assistant", text}`; `turn.completed` → `Cost{model:"codex", input_tokens, output_tokens, cost_usd: 0.0}` + turn_ended; `turn.failed`/`error` → `Message{role:"system", text: <raw error json or message>}` + turn_ended; everything else (reasoning, file_change, item.updated, turn.started, garbage) → nothing.

- [ ] **Step 1: Write failing tests**

`crates/helm-core/src/adapters/codex_parser.rs` (tests at bottom):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::SessionEvent;

    fn parse_fixture(name: &str) -> (Vec<SessionEvent>, Option<String>, u32) {
        let path = format!("{}/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
        let (mut events, mut thread_id, mut turns) = (Vec::new(), None, 0u32);
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let parsed = parse_line(line);
            events.extend(parsed.events);
            if parsed.thread_id.is_some() {
                thread_id = parsed.thread_id;
            }
            if parsed.turn_ended {
                turns += 1;
            }
        }
        (events, thread_id, turns)
    }

    #[test]
    fn simple_fixture_yields_message_and_zero_cost_usage() {
        let (events, thread_id, turns) = parse_fixture("codex-simple.jsonl");
        assert!(thread_id.is_some());
        assert_eq!(turns, 1);
        assert!(events.iter().any(|e| matches!(e, SessionEvent::Message { role, text } if role == "assistant" && text == "hi")));
        let cost = events.iter().find_map(|e| match e {
            SessionEvent::Cost { model, input_tokens, cost_usd, .. } => Some((model.clone(), *input_tokens, *cost_usd)),
            _ => None,
        }).expect("cost event");
        assert_eq!(cost.0, "codex");
        assert!(cost.1 > 0);
        assert_eq!(cost.2, 0.0);
    }

    #[test]
    fn tool_fixture_yields_shell_call_and_result() {
        let (events, _tid, _turns) = parse_fixture("codex-tool.jsonl");
        let call_id = events.iter().find_map(|e| match e {
            SessionEvent::ToolCall { id, name, input } => {
                assert_eq!(name, "shell");
                assert!(input["command"].as_str().unwrap().contains("echo fixture-test"));
                Some(id.clone())
            }
            _ => None,
        }).expect("tool call");
        match events.iter().find(|e| matches!(e, SessionEvent::ToolResult { .. })).expect("tool result") {
            SessionEvent::ToolResult { id, output, is_error } => {
                assert_eq!(*id, call_id);
                assert_eq!(output, "fixture-test\n");
                assert!(!is_error);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn turn_failed_and_garbage_handling() {
        let failed = parse_line(r#"{"type":"turn.failed","error":{"message":"boom"}}"#);
        assert!(failed.turn_ended);
        assert!(matches!(&failed.events[0], SessionEvent::Message { role, .. } if role == "system"));
        assert!(parse_line("garbage").events.is_empty());
        assert!(parse_line(r#"{"type":"item.completed","item":{"id":"i","type":"reasoning","text":"hmm"}}"#).events.is_empty());
    }
}
```

Add to `crates/helm-core/src/adapters/mod.rs`:
```rust
pub mod codex_parser;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core codex_parser`
Expected: FAIL to compile — `parse_line` not defined.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-core/src/adapters/codex_parser.rs`:
```rust
use helm_protocol::SessionEvent;
use serde_json::Value;

#[derive(Debug, Default)]
pub struct CodexParsed {
    pub events: Vec<SessionEvent>,
    pub thread_id: Option<String>,
    pub turn_ended: bool,
}

/// Stateless parser for `codex exec --json` output lines.
/// Pure: no I/O. Unknown or malformed lines produce zero events.
pub fn parse_line(line: &str) -> CodexParsed {
    let mut out = CodexParsed::default();
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return out;
    };
    match v["type"].as_str() {
        Some("thread.started") => {
            out.thread_id = v["thread_id"].as_str().map(String::from);
        }
        Some("item.started") if v["item"]["type"] == "command_execution" => {
            out.events.push(SessionEvent::ToolCall {
                id: v["item"]["id"].as_str().unwrap_or_default().into(),
                name: "shell".into(),
                input: serde_json::json!({ "command": v["item"]["command"] }),
            });
        }
        Some("item.completed") => match v["item"]["type"].as_str() {
            Some("agent_message") => {
                if let Some(text) = v["item"]["text"].as_str() {
                    out.events.push(SessionEvent::Message { role: "assistant".into(), text: text.into() });
                }
            }
            Some("command_execution") => {
                out.events.push(SessionEvent::ToolResult {
                    id: v["item"]["id"].as_str().unwrap_or_default().into(),
                    output: v["item"]["aggregated_output"].as_str().unwrap_or_default().into(),
                    is_error: v["item"]["exit_code"].as_i64().unwrap_or(0) != 0,
                });
            }
            _ => {} // reasoning, file_change, ...
        },
        Some("turn.completed") => {
            out.turn_ended = true;
            out.events.push(SessionEvent::Cost {
                model: "codex".into(),
                input_tokens: v["usage"]["input_tokens"].as_u64().unwrap_or(0),
                output_tokens: v["usage"]["output_tokens"].as_u64().unwrap_or(0),
                cost_usd: 0.0,
            });
        }
        Some("turn.failed") | Some("error") => {
            out.turn_ended = true;
            let text = v["error"]["message"].as_str().map(String::from).unwrap_or_else(|| v.to_string());
            out.events.push(SessionEvent::Message { role: "system".into(), text });
        }
        _ => {} // turn.started, item.updated, unknown
    }
    out
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core codex_parser`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add codex exec json parser with fixture tests"
```

---

### Task 4: Claude adapter — long-lived bidirectional process

**Files:**
- Create: `crates/helm-core/src/adapters/claude.rs`
- Modify: `crates/helm-core/src/adapters/mod.rs`, `crates/helm-core/src/engine.rs` (one delegation method)

**Interfaces:**
- Consumes: `ClaudeParser` (Task 2), `AdapterMsg`, `Engine::{emit, set_session_state}`, `Store::set_session_resume_token` (exists since Phase 1).
- Produces:
  - `Engine::set_session_resume_token(&self, session_id: i64, token: &str) -> Result<(), CoreError>` — delegation to the store (add in this task).
  - `adapters::claude::spawn(engine: Arc<Engine>, session_id: i64, worktree: PathBuf, command: String, extra_args: Vec<String>, resume: Option<String>, on_exit: Box<dyn FnOnce(bool) + Send>) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError>`
  - Behavior: spawns `<command> --print --output-format stream-json --input-format stream-json --verbose [--resume <token>] <extra_args...>` with cwd=worktree, stdin/stdout piped, stderr null. Emits `Status{Running}` immediately. One tokio task selects between the AdapterMsg channel and stdout lines: `Write(text)` → writes the user-message JSON line + emits/sets Running; `Interrupt`/`Kill`/channel-closed → `start_kill()` and keep draining; each stdout line goes through `ClaudeParser` — events emitted, captured session_id persisted via `set_session_resume_token`, `turn_ended` → emits/sets `WaitingForInput`. On stdout EOF: `child.wait()`, call `on_exit(status.success())` exactly once.

- [ ] **Step 1: Write the failing integration test (fake CLI script)**

`crates/helm-core/src/adapters/claude.rs` (tests at bottom):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::AdapterMsg;
    use crate::{Engine, HelmConfig};
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command as StdCommand;
    use std::sync::Arc;
    use std::time::Duration;

    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = StdCommand::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap();
            assert!(out.status.success());
        };
        sh(&["init", "-b", "main"]);
        sh(&["config", "user.email", "t@t"]);
        sh(&["config", "user.name", "T"]);
        std::fs::write(dir.path().join("f"), "x").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-m", "init"]);
        dir
    }

    /// Fake claude: prints init, then per stdin line replays one assistant+result turn.
    /// Also dumps its argv to args.txt so the test can assert the flags.
    /// The output dir is BAKED INTO the script (no env vars — parallel tests
    /// in one process would race on std::env::set_var).
    fn write_fake_claude(dir: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("fake-claude.sh");
        std::fs::write(&script, format!(r#"#!/bin/sh
printf '%%s\n' "$@" > "{out}/args.txt"
echo '{{"type":"system","subtype":"init","session_id":"sess-fake-1","model":"claude-fable-5"}}'
while read -r _line; do
  echo '{{"type":"assistant","message":{{"model":"claude-fable-5","content":[{{"type":"text","text":"hello from fake"}}],"usage":{{"input_tokens":1,"output_tokens":2}}}}}}'
  echo '{{"type":"result","subtype":"success","result":"hello from fake","total_cost_usd":0.01,"usage":{{"input_tokens":1,"output_tokens":2}},"session_id":"sess-fake-1","num_turns":1}}'
done
"#, out = dir.display())).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        script
    }

    async fn wait_for<F: Fn(&[helm_protocol::EventEnvelope]) -> bool>(
        engine: &Engine,
        sid: i64,
        pred: F,
    ) -> Vec<helm_protocol::EventEnvelope> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let events = engine.events_since(sid, 0).unwrap();
                if pred(&events) {
                    return events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("timed out")
    }

    #[tokio::test]
    async fn full_turn_lifecycle_with_fake_claude() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            Engine::new(&dir.path().join("db"), dir.path().join("wt"), HelmConfig::default()).unwrap(),
        );
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "cl").await.unwrap();
        let s = engine.create_session(w.id, "claude", AdapterMode::Structured).unwrap();
        let script = write_fake_claude(dir.path());

        let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            Some("resume-me".into()),
            Box::new(move |ok| { let _ = done_tx.send(ok); }),
        )
        .unwrap();

        tx.send(AdapterMsg::Write("do the thing".into())).unwrap();

        let events = wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::WaitingForInput }))
        })
        .await;
        assert!(events.iter().any(|e| matches!(&e.event, SessionEvent::Message { text, .. } if text == "hello from fake")));
        assert!(events.iter().any(|e| matches!(&e.event, SessionEvent::Cost { cost_usd, .. } if *cost_usd > 0.0)));

        // resume token persisted from the init event
        let session = engine.list_sessions(w.id).unwrap().remove(0);
        assert_eq!(session.resume_token.as_deref(), Some("sess-fake-1"));
        assert_eq!(session.state, SessionState::WaitingForInput);

        // flags: structured mode + resume passed through
        let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert!(args.contains("--output-format"));
        assert!(args.contains("stream-json"));
        assert!(args.contains("--resume"));
        assert!(args.contains("resume-me"));

        tx.send(AdapterMsg::Kill).unwrap();
        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called");
        // killed => non-success is fine; the engine's on_exit decides final state
        let _ = ok;
    }
}
```

Add to `crates/helm-core/src/adapters/mod.rs`:
```rust
pub mod claude;
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core adapters::claude`
Expected: FAIL to compile — `spawn` not defined in claude module.

- [ ] **Step 3: Implement**

Add to `crates/helm-core/src/engine.rs` (`impl Engine`):
```rust
    pub fn set_session_resume_token(&self, session_id: i64, token: &str) -> Result<(), CoreError> {
        self.store.set_session_resume_token(session_id, token)
    }
```

Prepend to `crates/helm-core/src/adapters/claude.rs`:
```rust
use super::claude_parser::ClaudeParser;
use super::AdapterMsg;
use crate::{CoreError, Engine};
use helm_protocol::{SessionEvent, SessionState};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// Spawn a long-lived bidirectional Claude Code process in structured mode.
/// One process serves the whole session; each Write is one user turn.
pub fn spawn(
    engine: Arc<Engine>,
    session_id: i64,
    worktree: PathBuf,
    command: String,
    extra_args: Vec<String>,
    resume: Option<String>,
    on_exit: Box<dyn FnOnce(bool) + Send>,
) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError> {
    let mut cmd = tokio::process::Command::new(&command);
    cmd.args(["--print", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose"]);
    if let Some(token) = &resume {
        cmd.args(["--resume", token]);
    }
    cmd.args(&extra_args)
        .current_dir(&worktree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Setup(format!("spawn {command} failed: {e}")))?;
    let mut stdin = child.stdin.take().expect("stdin piped");
    let stdout = child.stdout.take().expect("stdout piped");

    engine.emit(session_id, SessionEvent::Status { state: SessionState::Running })?;

    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<AdapterMsg>();

    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let mut parser = ClaudeParser::new();
        let mut on_exit = Some(on_exit);
        loop {
            tokio::select! {
                msg = in_rx.recv() => match msg {
                    Some(AdapterMsg::Write(text)) => {
                        let user_line = serde_json::json!({
                            "type": "user",
                            "message": { "role": "user", "content": [{ "type": "text", "text": text }] }
                        });
                        let payload = format!("{user_line}\n");
                        if stdin.write_all(payload.as_bytes()).await.is_err() {
                            // process gone; drain to EOF below
                            continue;
                        }
                        let _ = engine.emit(session_id, SessionEvent::Status { state: SessionState::Running });
                        let _ = engine.set_session_state(session_id, SessionState::Running);
                    }
                    Some(AdapterMsg::Interrupt) | Some(AdapterMsg::Kill) | None => {
                        let _ = child.start_kill();
                        // keep looping: drain stdout until EOF, then reap below
                    }
                },
                line = lines.next_line() => match line {
                    Ok(Some(l)) => {
                        let parsed = parser.parse_line(&l);
                        for event in parsed.events {
                            let _ = engine.emit(session_id, event);
                        }
                        if let Some(sid) = parsed.session_id {
                            let _ = engine.set_session_resume_token(session_id, &sid);
                        }
                        if parsed.turn_ended {
                            let _ = engine.emit(session_id, SessionEvent::Status { state: SessionState::WaitingForInput });
                            let _ = engine.set_session_state(session_id, SessionState::WaitingForInput);
                        }
                    }
                    Ok(None) | Err(_) => break, // stdout EOF: process exiting
                },
            }
        }
        let success = child.wait().await.map(|s| s.success()).unwrap_or(false);
        if let Some(f) = on_exit.take() {
            f(success);
        }
    });

    Ok(in_tx)
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core adapters::claude && cargo test -p helm-core`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add claude structured adapter with resume support"
```

---

### Task 5: Codex adapter — process-per-turn with resume

**Files:**
- Create: `crates/helm-core/src/adapters/codex.rs`
- Modify: `crates/helm-core/src/adapters/mod.rs`

**Interfaces:**
- Consumes: `codex_parser::parse_line` (Task 3), `AdapterMsg`, `Engine::{emit, set_session_state, set_session_resume_token}`.
- Produces:
  - `adapters::codex::spawn(engine: Arc<Engine>, session_id: i64, worktree: PathBuf, command: String, extra_args: Vec<String>, resume: Option<String>, on_exit: Box<dyn FnOnce(bool) + Send>) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError>`
  - Behavior: no process at spawn — emits `Status{WaitingForInput}` (codex is turn-based; nothing runs until the first send). Each `Write(text)` runs one child: first turn `<command> exec --json <extra_args...> <text>`, later turns `<command> exec resume <thread_id> --json <extra_args...> <text>`; cwd=worktree, stdout piped, stderr null, stdin null. During a turn: stdout lines → `parse_line` → emit; `thread_id` captured → `set_session_resume_token`; `Interrupt`/`Kill` kills the current child. Turn end (child exit): emit/set `WaitingForInput` (unless Kill → loop exits). `Kill` or channel-closed when idle → exit loop → `on_exit(true)` (a codex session has no long-lived process to fail; explicit kill is a clean end — the engine's on_exit maps success + was_interrupted appropriately). A `Write` arriving mid-turn is rejected with an emitted `Message{role:"system", text:"turn in progress"}`.

- [ ] **Step 1: Write the failing integration test (fake CLI script)**

`crates/helm-core/src/adapters/codex.rs` (tests at bottom):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::AdapterMsg;
    use crate::{Engine, HelmConfig};
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command as StdCommand;
    use std::sync::Arc;
    use std::time::Duration;

    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = StdCommand::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap();
            assert!(out.status.success());
        };
        sh(&["init", "-b", "main"]);
        sh(&["config", "user.email", "t@t"]);
        sh(&["config", "user.name", "T"]);
        std::fs::write(dir.path().join("f"), "x").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-m", "init"]);
        dir
    }

    /// Fake codex: appends argv to calls.log, emits a canned turn.
    /// Output dir baked into the script — no env vars (parallel-test safety).
    fn write_fake_codex(dir: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("fake-codex.sh");
        std::fs::write(&script, format!(r#"#!/bin/sh
printf '%%s\n' "$*" >> "{out}/calls.log"
echo '{{"type":"thread.started","thread_id":"thread-fake-9"}}'
echo '{{"type":"turn.started"}}'
echo '{{"type":"item.completed","item":{{"id":"item_0","type":"agent_message","text":"codex says hi"}}}}'
echo '{{"type":"turn.completed","usage":{{"input_tokens":10,"cached_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0}}}}'
"#, out = dir.display())).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        script
    }

    async fn wait_for<F: Fn(&[helm_protocol::EventEnvelope]) -> bool>(
        engine: &Engine,
        sid: i64,
        pred: F,
    ) -> Vec<helm_protocol::EventEnvelope> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let events = engine.events_since(sid, 0).unwrap();
                if pred(&events) {
                    return events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("timed out")
    }

    #[tokio::test]
    async fn two_turns_use_resume_on_second_call() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            Engine::new(&dir.path().join("db"), dir.path().join("wt"), HelmConfig::default()).unwrap(),
        );
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "cx").await.unwrap();
        let s = engine.create_session(w.id, "codex", AdapterMode::Structured).unwrap();
        let script = write_fake_codex(dir.path());

        let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            None,
            Box::new(move |ok| { let _ = done_tx.send(ok); }),
        )
        .unwrap();

        tx.send(AdapterMsg::Write("first prompt".into())).unwrap();
        let events = wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| matches!(&e.event, SessionEvent::Message { text, .. } if text == "codex says hi"))
        })
        .await;
        assert!(events.iter().any(|e| matches!(&e.event, SessionEvent::Cost { model, .. } if model == "codex")));

        // wait until back to WaitingForInput, then send turn 2
        wait_for(&engine, s.id, |evs| {
            evs.iter().filter(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::WaitingForInput })).count() >= 2
        })
        .await;
        tx.send(AdapterMsg::Write("second prompt".into())).unwrap();
        wait_for(&engine, s.id, |evs| {
            evs.iter().filter(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::WaitingForInput })).count() >= 3
        })
        .await;

        let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("exec --json"), "first call: {}", lines[0]);
        assert!(lines[0].contains("first prompt"));
        assert!(lines[1].starts_with("exec resume thread-fake-9 --json"), "second call: {}", lines[1]);
        assert!(lines[1].contains("second prompt"));

        let session = engine.list_sessions(w.id).unwrap().remove(0);
        assert_eq!(session.resume_token.as_deref(), Some("thread-fake-9"));

        tx.send(AdapterMsg::Kill).unwrap();
        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called");
        assert!(ok, "idle kill is a clean end");
    }
}
```

Add to `crates/helm-core/src/adapters/mod.rs`:
```rust
pub mod codex;
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core adapters::codex`
Expected: FAIL to compile — `spawn` not defined in codex module.

- [ ] **Step 3: Implement**

Prepend to `crates/helm-core/src/adapters/codex.rs`:
```rust
use super::codex_parser;
use super::AdapterMsg;
use crate::{CoreError, Engine};
use helm_protocol::{SessionEvent, SessionState};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

/// Turn-based Codex adapter: one `codex exec --json` child per user turn,
/// continued across turns with `codex exec resume <thread_id> --json`.
pub fn spawn(
    engine: Arc<Engine>,
    session_id: i64,
    worktree: PathBuf,
    command: String,
    extra_args: Vec<String>,
    resume: Option<String>,
    on_exit: Box<dyn FnOnce(bool) + Send>,
) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError> {
    engine.emit(session_id, SessionEvent::Status { state: SessionState::WaitingForInput })?;
    let _ = engine.set_session_state(session_id, SessionState::WaitingForInput);

    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<AdapterMsg>();

    tokio::spawn(async move {
        let mut thread_id: Option<String> = resume;
        let mut killed = false;

        'session: while let Some(msg) = in_rx.recv().await {
            let text = match msg {
                AdapterMsg::Write(text) => text,
                AdapterMsg::Interrupt => continue, // nothing running while idle
                AdapterMsg::Kill => break 'session,
            };

            let mut cmd = tokio::process::Command::new(&command);
            match &thread_id {
                Some(t) => { cmd.args(["exec", "resume", t, "--json"]); }
                None => { cmd.args(["exec", "--json"]); }
            }
            cmd.args(&extra_args)
                .arg(&text)
                .current_dir(&worktree)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = engine.emit(session_id, SessionEvent::Message {
                        role: "system".into(),
                        text: format!("failed to start codex turn: {e}"),
                    });
                    continue;
                }
            };
            let _ = engine.emit(session_id, SessionEvent::Status { state: SessionState::Running });
            let _ = engine.set_session_state(session_id, SessionState::Running);

            let stdout = child.stdout.take().expect("stdout piped");
            let mut lines = BufReader::new(stdout).lines();
            'turn: loop {
                tokio::select! {
                    msg = in_rx.recv() => match msg {
                        Some(AdapterMsg::Interrupt) => { let _ = child.start_kill(); }
                        Some(AdapterMsg::Kill) | None => { let _ = child.start_kill(); killed = true; }
                        Some(AdapterMsg::Write(_)) => {
                            let _ = engine.emit(session_id, SessionEvent::Message {
                                role: "system".into(),
                                text: "turn in progress; wait for it to finish".into(),
                            });
                        }
                    },
                    line = lines.next_line() => match line {
                        Ok(Some(l)) => {
                            let parsed = codex_parser::parse_line(&l);
                            for event in parsed.events {
                                let _ = engine.emit(session_id, event);
                            }
                            if let Some(t) = parsed.thread_id {
                                let _ = engine.set_session_resume_token(session_id, &t);
                                thread_id = Some(t);
                            }
                        }
                        Ok(None) | Err(_) => break 'turn, // turn's child exited
                    },
                }
            }
            let _ = child.wait().await;
            if killed {
                break 'session;
            }
            let _ = engine.emit(session_id, SessionEvent::Status { state: SessionState::WaitingForInput });
            let _ = engine.set_session_state(session_id, SessionState::WaitingForInput);
        }

        // Codex has no long-lived process: reaching here (Kill or channel closed)
        // is a clean session end; the engine's on_exit maps interrupt intent.
        on_exit(true);
    });

    Ok(in_tx)
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core adapters::codex && cargo test -p helm-core`
Expected: all PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): add codex turn-based adapter with thread resume"
```

---

### Task 6: Engine routing + structured defaults + newline ownership

**Files:**
- Modify: `crates/helm-core/src/engine.rs`, `crates/helm-core/src/config.rs`

**Interfaces:**
- Consumes: `claude::spawn`, `codex::spawn` (Tasks 4-5), existing `pty::spawn`, `Runtime`, `checkpoint`.
- Produces:
  - `Engine::start_session` routes `AdapterMode::Structured` by `def.name`: `"claude"` → `claude::spawn`, `"codex"` → `codex::spawn`, anything else → `CoreError::Setup("no structured adapter for '<name>'; set adapter = \"pty\"")`. Both receive `session.resume_token.clone()` (None on fresh sessions — the plumbing is what matters) and the same `on_exit` closure the PTY arm uses (extract it into a local helper `fn build_on_exit(engine: Arc<Engine>, sid: i64) -> Box<dyn FnOnce(bool) + Send>` inside engine.rs).
  - `HelmConfig::default()` now marks `claude` and `codex` as `AdapterMode::Structured` (users can still override to pty in config.toml).
  - Newline ownership moves: `send_to_session` sends RAW text for structured sessions and `text + "\n"` only when `session.adapter == AdapterMode::Pty` (the session row already tells us).

- [ ] **Step 1: Write/adjust the failing tests**

In `crates/helm-core/src/config.rs` tests, update the default-adapter assertion:
```rust
        assert_eq!(cfg.agent("claude").unwrap().adapter, AdapterMode::Structured);
        assert_eq!(cfg.agent("codex").unwrap().adapter, AdapterMode::Structured);
```
(replacing the old `Pty` assertion in `missing_file_yields_defaults`).

In `crates/helm-core/src/engine.rs` tests, replace `unknown_agent_is_not_found_and_structured_is_setup_error` with:
```rust
    #[tokio::test]
    async fn unknown_agent_and_unknown_structured_name_error_cleanly() {
        let repo = temp_repo();
        let (_dir, engine) = temp_engine_with(cat_config());
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "bad").await.unwrap();
        assert!(matches!(engine.start_session(w.id, "nope").await, Err(CoreError::NotFound(_))));

        let (_dir2, engine2) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "mystery".into(),
                command: "mystery".into(),
                args: vec![],
                adapter: AdapterMode::Structured,
            }],
        });
        let p2 = engine2.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w2 = engine2.create_workspace(p2.id, "structured").await.unwrap();
        assert!(matches!(engine2.start_session(w2.id, "mystery").await, Err(CoreError::Setup(_))));
    }
```

Add an end-to-end routing test in `crates/helm-core/src/engine.rs` tests (structured claude via a fake script, exercising `start_session` + `send_to_session` raw-text path):
```rust
    #[tokio::test]
    async fn start_session_routes_structured_claude_and_sends_raw_text() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        // Fake claude that records the raw stdin line it receives.
        // Output dir baked in — no env vars (parallel-test safety).
        let script = dir.path().join("fake-claude.sh");
        std::fs::write(&script, format!(r#"#!/bin/sh
echo '{{"type":"system","subtype":"init","session_id":"sess-route-1","model":"m"}}'
while read -r line; do
  printf '%%s' "$line" > "{out}/stdin-line.txt"
  echo '{{"type":"result","subtype":"success","result":"ok","total_cost_usd":0.001,"usage":{{"input_tokens":1,"output_tokens":1}},"session_id":"sess-route-1"}}'
done
"#, out = dir.path().display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let (_edir, engine) = temp_engine_with(crate::HelmConfig {
            agents: vec![crate::AgentDef {
                name: "claude".into(),
                command: script.to_string_lossy().to_string(),
                args: vec![],
                adapter: AdapterMode::Structured,
            }],
        });
        let p = engine.create_project("p", &repo.path().to_string_lossy(), "main", None).unwrap();
        let w = engine.create_workspace(p.id, "route").await.unwrap();
        let session = engine.start_session(w.id, "claude").await.unwrap();

        engine.send_to_session(session.id, "raw text no newline").await.unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let evs = engine.events_since(session.id, 0).unwrap();
                if evs.iter().any(|e| matches!(&e.event, SessionEvent::Status { state: SessionState::WaitingForInput })
                    && evs.iter().any(|e| matches!(&e.event, SessionEvent::Cost { .. })))
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();

        // The adapter received ONE clean JSON line whose text is the raw string.
        let received = std::fs::read_to_string(dir.path().join("stdin-line.txt")).unwrap();
        let v: serde_json::Value = serde_json::from_str(received.trim()).unwrap();
        assert_eq!(v["message"]["content"][0]["text"], "raw text no newline");

        // checkpoint still made before the turn
        assert_eq!(engine.checkpoints(w.id).await.unwrap().len(), 1);
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core engine && cargo test -p helm-core config`
Expected: config test FAILS (defaults still Pty); routing test FAILS (`start_session` returns the Plan-2 "structured adapters land in Plan 3" Setup error).

- [ ] **Step 3: Implement**

`crates/helm-core/src/config.rs` — in `Default for HelmConfig`, change the builtin closure:
```rust
        let builtin = |name: &str| AgentDef {
            name: name.into(),
            command: name.into(),
            args: Vec::new(),
            adapter: AdapterMode::Structured,
        };
```

`crates/helm-core/src/engine.rs` — extract the on_exit builder (private, module level) and reuse in all arms:
```rust
fn build_on_exit(engine: Arc<Engine>, sid: i64) -> Box<dyn FnOnce(bool) + Send> {
    Box::new(move |success| {
        let state = if success {
            SessionState::Done
        } else if engine.runtime.was_interrupted(sid) {
            SessionState::Interrupted
        } else {
            SessionState::Errored
        };
        let _ = engine.emit(sid, SessionEvent::Status { state });
        let _ = engine.set_session_state(sid, state);
        engine.runtime.remove(sid);
    })
}
```
(This is the same body currently inlined in `start_session` for the PTY arm — move it out, keep behavior identical; adjust for the actual field/method names in the file.)

In `start_session`, replace the `if def.adapter != AdapterMode::Pty { return Err(...) }` guard + pty spawn with routing:
```rust
        let on_exit = build_on_exit(self.clone(), session.id);
        let worktree_path = std::path::PathBuf::from(&workspace.worktree_path);
        let tx = match def.adapter {
            AdapterMode::Pty => crate::adapters::pty::spawn(
                self.clone(),
                session.id,
                worktree_path,
                def.command,
                def.args,
                on_exit,
            )?,
            AdapterMode::Structured => match def.name.as_str() {
                "claude" => crate::adapters::claude::spawn(
                    self.clone(),
                    session.id,
                    worktree_path,
                    def.command,
                    def.args,
                    session.resume_token.clone(),
                    on_exit,
                )?,
                "codex" => crate::adapters::codex::spawn(
                    self.clone(),
                    session.id,
                    worktree_path,
                    def.command,
                    def.args,
                    session.resume_token.clone(),
                    on_exit,
                )?,
                other => {
                    return Err(CoreError::Setup(format!(
                        "no structured adapter for '{other}'; set adapter = \"pty\""
                    )))
                }
            },
        };
```
Note: the structured arms must not leave the freshly created session row stateless on error — the early return for `other` happens after `create_session`; that matches the PTY arm's existing behavior when `pty::spawn` fails (session row exists, state Starting). Acceptable and consistent; do not add cleanup.

In `send_to_session`, replace the Write construction:
```rust
        let payload = match session.adapter {
            helm_protocol::AdapterMode::Pty => format!("{text}\n"),
            helm_protocol::AdapterMode::Structured => text.to_string(),
        };
        tx.send(crate::adapters::AdapterMsg::Write(payload))
            .map_err(|_| CoreError::NotFound(format!("running session {session_id}")))?;
```
(`session` is already fetched in this method for the checkpoint; reuse it.)

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --workspace`
Expected: all PASS (including Phase-2 PTY lifecycle tests — the `\n` behavior for PTY sessions is unchanged).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/
git commit -m "feat(core): route structured sessions to claude and codex adapters"
```

---

### Task 7: Socket-level integration + docs + full verification

**Files:**
- Test: `crates/helmd/tests/rpc.rs`
- Modify: `README.md`

**Interfaces:**
- Consumes: everything.
- Produces: proof the whole structured path works over the wire, and honest docs.

- [ ] **Step 1: Write the failing socket-level test**

Append to `crates/helmd/tests/rpc.rs`:
```rust
#[tokio::test]
async fn structured_claude_session_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();

    let script = dir.path().join("fake-claude.sh");
    std::fs::write(&script, r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"sess-sock-1","model":"claude-fable-5"}'
while read -r _line; do
  echo '{"type":"assistant","message":{"model":"claude-fable-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"echo hi"}}],"usage":{"input_tokens":1,"output_tokens":1}}}'
  echo '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"hi","is_error":false}]}}'
  echo '{"type":"assistant","message":{"model":"claude-fable-5","content":[{"type":"text","text":"all done"}],"usage":{"input_tokens":1,"output_tokens":2}}}'
  echo '{"type":"result","subtype":"success","result":"all done","total_cost_usd":0.02,"usage":{"input_tokens":2,"output_tokens":3},"session_id":"sess-sock-1"}'
done
"#).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let config = helm_core::HelmConfig {
        agents: vec![helm_core::AgentDef {
            name: "claude".into(),
            command: script.to_string_lossy().to_string(),
            args: vec![],
            adapter: helm_protocol::AdapterMode::Structured,
        }],
    };
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), config).unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = call(&mut c, 1, "project.create", serde_json::json!({
        "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
    })).await;
    let pid = p.result.unwrap()["id"].as_i64().unwrap();
    let w = call(&mut c, 2, "workspace.create", serde_json::json!({"project_id": pid, "name": "structured"})).await;
    let wid = w.result.unwrap()["id"].as_i64().unwrap();
    let s = call(&mut c, 3, "session.start", serde_json::json!({"workspace_id": wid, "agent": "claude"})).await;
    let sid = s.result.unwrap()["id"].as_i64().unwrap();

    call(&mut c, 4, "session.send", serde_json::json!({"session_id": sid, "text": "run it"})).await;

    // poll until the full structured turn is in the log
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let events = loop {
        let evs = call(&mut c, 5, "session.events", serde_json::json!({"session_id": sid, "after_seq": 0})).await;
        let arr = evs.result.unwrap();
        let types: Vec<String> = arr.as_array().unwrap().iter()
            .map(|e| e["event"]["type"].as_str().unwrap_or("").to_string()).collect();
        if types.contains(&"tool_call".to_string())
            && types.contains(&"tool_result".to_string())
            && types.contains(&"cost".to_string())
        {
            break arr;
        }
        assert!(std::time::Instant::now() < deadline, "structured events not seen; got {types:?}");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    let arr = events.as_array().unwrap();
    assert!(arr.iter().any(|e| e["event"]["type"] == "message" && e["event"]["text"] == "all done"));
    assert!(arr.iter().any(|e| e["event"]["type"] == "tool_call" && e["event"]["name"] == "Bash"));

    // usage recorded from the Cost event
    let usage = call(&mut c, 6, "usage.summary", serde_json::json!({"workspace_id": wid})).await;
    let u = usage.result.unwrap();
    assert_eq!(u["input_tokens"], 2);
    assert_eq!(u["output_tokens"], 3);
    assert!((u["cost_usd"].as_f64().unwrap() - 0.02).abs() < 1e-9);
}
```

- [ ] **Step 2: Run test to verify it passes against the finished stack**

Run: `cargo test -p helmd structured`
Expected: PASS (this is an end-to-end assembly test; everything it exercises was built in Tasks 1-6. If it fails, the failure is a real integration bug — fix it before proceeding).

- [ ] **Step 3: Full workspace verification**

Run: `cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace`
Expected: everything green.

- [ ] **Step 4: Optional live smoke with the REAL claude CLI**

If `claude` is installed and logged in: in a scratch `HELM_DATA_DIR` (short path, e.g. `/tmp/helm-p3`), start helmd, create a project/workspace over `nc`, `session.start` agent `claude` (structured default), `session.send` `"Reply with exactly: hi"`, and confirm `session.events` shows `message`/`cost` events and `usage.summary` is non-zero. Record the transcript in your report. Kill only the daemon you started. (Skip gracefully if claude isn't available — the fake-CLI tests are the gate.)

- [ ] **Step 5: Update README.md**

In the Status paragraph, replace the "structured adapters ... in progress" sentence with:
```markdown
**Status:** pre-alpha. Engine, PTY sessions, and structured adapters (Claude Code
stream-json, Codex exec --json) work; the desktop app is in progress.
```
In the config example section, add after the aider example:
```markdown
`claude` and `codex` default to structured mode — Helm parses their JSON streams
into typed events (messages, tool calls/results, real token/cost usage) instead of
scraping a terminal. Set `adapter = "pty"` on any agent to fall back to a plain
terminal session.
```

- [ ] **Step 6: Commit**

```bash
git add crates/helmd/ README.md
git commit -m "test: add socket-level structured session coverage and docs"
```

---

## Done means

- `cargo test --workspace` green; clippy warning-clean.
- Fixture-tested parsers for both CLIs; fake-CLI adapter tests proving: Claude long-lived process with resume flag pass-through and per-turn WaitingForInput; Codex per-turn spawn with `exec resume <thread_id>` on turn 2; resume tokens persisted on the session row; Cost events landing in `usage.summary`.
- `session.start` with default config launches claude/codex structured; any CLI still works via `adapter = "pty"`.
- Deferred (recorded, not built): PermissionRequest events via `--permission-prompt-tool` (needs an MCP permission server — Plan 4 alongside the UI that would render them); Claude `--include-partial-messages` streaming deltas (UI concern); codex `app-server` JSON-RPC mode (experimental upstream; exec+resume is stable).
