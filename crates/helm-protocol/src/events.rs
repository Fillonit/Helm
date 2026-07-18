use crate::SessionState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    Message {
        role: String,
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    PermissionRequest {
        request_id: String,
        description: String,
    },
    Cost {
        model: String,
        input_tokens: u64,
        output_tokens: u64,
        cost_usd: f64,
    },
    Status {
        state: SessionState,
    },
    PtyOutput {
        data_base64: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub session_id: i64,
    pub seq: i64,
    pub event: SessionEvent,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_event_is_internally_tagged() {
        let e = SessionEvent::Message {
            role: "assistant".into(),
            text: "hi".into(),
        };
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
            event: SessionEvent::Status {
                state: crate::SessionState::Running,
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert_eq!(serde_json::from_str::<EventEnvelope>(&json).unwrap(), env);
    }
}
