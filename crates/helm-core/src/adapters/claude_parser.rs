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
        let cost = events
            .iter()
            .find_map(|e| match e {
                SessionEvent::Cost {
                    model,
                    cost_usd,
                    output_tokens,
                    ..
                } => Some((model.clone(), *cost_usd, *output_tokens)),
                _ => None,
            })
            .expect("cost event");
        assert_eq!(cost.0, "claude-fable-5");
        assert!(cost.1 > 0.0);
        assert!(cost.2 > 0);
    }

    #[test]
    fn tool_fixture_yields_call_result_pair_with_matching_ids() {
        let (events, _sid, _turns) = parse_fixture("claude-tool.jsonl");
        let call_id = events
            .iter()
            .find_map(|e| match e {
                SessionEvent::ToolCall { id, name, input } => {
                    assert_eq!(name, "Bash");
                    assert_eq!(input["command"], "echo fixture-test");
                    Some(id.clone())
                }
                _ => None,
            })
            .expect("tool call");
        let result = events
            .iter()
            .find_map(|e| match e {
                SessionEvent::ToolResult {
                    id,
                    output,
                    is_error,
                } => Some((id.clone(), output.clone(), *is_error)),
                _ => None,
            })
            .expect("tool result");
        assert_eq!(result.0, call_id);
        assert_eq!(result.1, "fixture-test");
        assert!(!result.2);
        assert!(events
            .iter()
            .any(|e| matches!(e, SessionEvent::Message { text, .. } if text == "done")));
    }

    #[test]
    fn garbage_and_unknown_lines_yield_nothing() {
        let mut p = ClaudeParser::new();
        assert!(p.parse_line("not json at all").events.is_empty());
        assert!(p
            .parse_line(r#"{"type":"rate_limit_event","rate_limit_info":{}}"#)
            .events
            .is_empty());
        assert!(p
            .parse_line(r#"{"type":"system","subtype":"hook_started"}"#)
            .events
            .is_empty());
        assert!(!p.parse_line("not json at all").turn_ended);
    }

    #[test]
    fn tool_result_array_content_is_flattened() {
        let mut p = ClaudeParser::new();
        let line = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"line1"},{"type":"text","text":"line2"}],"is_error":true}]}}"#;
        let parsed = p.parse_line(line);
        assert_eq!(parsed.events.len(), 1);
        match &parsed.events[0] {
            SessionEvent::ToolResult {
                id,
                output,
                is_error,
            } => {
                assert_eq!(id, "t1");
                assert_eq!(output, "line1\nline2");
                assert!(*is_error);
            }
            other => panic!("expected tool result, got {other:?}"),
        }
    }
}
