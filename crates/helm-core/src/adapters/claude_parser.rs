use helm_protocol::SessionEvent;
use serde_json::Value;

/// Stateful parser for Claude Code's stream-json output.
/// Pure: no I/O. Unknown or malformed lines produce zero events.
pub struct ClaudeParser {
    model: Option<String>,
    /// Claude Code reports `total_cost_usd` cumulatively for the process, so we
    /// track the last value and emit each turn's incremental cost.
    last_total_cost: f64,
}

#[derive(Debug, Default)]
pub struct ClaudeParsed {
    pub events: Vec<SessionEvent>,
    pub session_id: Option<String>,
    pub turn_ended: bool,
}

impl ClaudeParser {
    pub fn new() -> Self {
        ClaudeParser {
            model: None,
            last_total_cost: 0.0,
        }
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
                if let Some(total) = v["total_cost_usd"].as_f64() {
                    // Per-turn cost = cumulative delta (guarded non-negative).
                    let turn_cost = (total - self.last_total_cost).max(0.0);
                    self.last_total_cost = total;
                    // "Input" reflects every token the model processed this turn:
                    // fresh input + cache-creation + cache-read. Showing only the
                    // uncached `input_tokens` made the cost look impossible.
                    let usage = &v["usage"];
                    let input_tokens = usage["input_tokens"].as_u64().unwrap_or(0)
                        + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0)
                        + usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
                    out.events.push(SessionEvent::Cost {
                        model: self.model.clone().unwrap_or_default(),
                        input_tokens,
                        output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
                        cost_usd: turn_cost,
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
    fn cost_is_per_turn_delta_and_input_includes_cache_tokens() {
        let cost_of = |r: &ClaudeParsed| -> (f64, u64) {
            r.events
                .iter()
                .find_map(|e| match e {
                    SessionEvent::Cost {
                        cost_usd,
                        input_tokens,
                        ..
                    } => Some((*cost_usd, *input_tokens)),
                    _ => None,
                })
                .expect("cost event")
        };
        let mut p = ClaudeParser::new();
        p.parse_line(
            r#"{"type":"system","subtype":"init","model":"claude-fable-5","session_id":"s"}"#,
        );
        // Turn 1: cumulative total 0.30; input = 2 fresh + 10000 cache-create + 500 cache-read.
        let r1 = p.parse_line(
            r#"{"type":"result","subtype":"success","total_cost_usd":0.30,"usage":{"input_tokens":2,"cache_creation_input_tokens":10000,"cache_read_input_tokens":500,"output_tokens":127},"session_id":"s"}"#,
        );
        let (c1, in1) = cost_of(&r1);
        assert!((c1 - 0.30).abs() < 1e-9, "turn 1 cost {c1}");
        assert_eq!(in1, 10502, "input sums fresh + cache tokens");
        // Turn 2: cumulative 0.50 -> per-turn delta 0.20.
        let r2 = p.parse_line(
            r#"{"type":"result","subtype":"success","total_cost_usd":0.50,"usage":{"input_tokens":5,"cache_read_input_tokens":11000,"output_tokens":80},"session_id":"s"}"#,
        );
        let (c2, in2) = cost_of(&r2);
        assert!((c2 - 0.20).abs() < 1e-9, "turn 2 delta {c2}");
        assert_eq!(in2, 11005);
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
