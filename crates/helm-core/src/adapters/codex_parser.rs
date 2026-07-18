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
                    out.events.push(SessionEvent::Message {
                        role: "assistant".into(),
                        text: text.into(),
                    });
                }
            }
            Some("command_execution") => {
                out.events.push(SessionEvent::ToolResult {
                    id: v["item"]["id"].as_str().unwrap_or_default().into(),
                    output: v["item"]["aggregated_output"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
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
            let text = v["error"]["message"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| v.to_string());
            out.events.push(SessionEvent::Message {
                role: "system".into(),
                text,
            });
        }
        _ => {} // turn.started, item.updated, unknown
    }
    out
}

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
        let cost = events
            .iter()
            .find_map(|e| match e {
                SessionEvent::Cost {
                    model,
                    input_tokens,
                    cost_usd,
                    ..
                } => Some((model.clone(), *input_tokens, *cost_usd)),
                _ => None,
            })
            .expect("cost event");
        assert_eq!(cost.0, "codex");
        assert!(cost.1 > 0);
        assert_eq!(cost.2, 0.0);
    }

    #[test]
    fn tool_fixture_yields_shell_call_and_result() {
        let (events, _tid, _turns) = parse_fixture("codex-tool.jsonl");
        let call_id = events
            .iter()
            .find_map(|e| match e {
                SessionEvent::ToolCall { id, name, input } => {
                    assert_eq!(name, "shell");
                    assert!(input["command"]
                        .as_str()
                        .unwrap()
                        .contains("echo fixture-test"));
                    Some(id.clone())
                }
                _ => None,
            })
            .expect("tool call");
        match events
            .iter()
            .find(|e| matches!(e, SessionEvent::ToolResult { .. }))
            .expect("tool result")
        {
            SessionEvent::ToolResult {
                id,
                output,
                is_error,
            } => {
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
        assert!(
            matches!(&failed.events[0], SessionEvent::Message { role, .. } if role == "system")
        );
        assert!(parse_line("garbage").events.is_empty());
        assert!(parse_line(
            r#"{"type":"item.completed","item":{"id":"i","type":"reasoning","text":"hmm"}}"#
        )
        .events
        .is_empty());
    }
}
