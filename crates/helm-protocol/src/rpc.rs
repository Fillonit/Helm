use crate::EventEnvelope;
use serde::{Deserialize, Serialize};

pub const ERR_INVALID_REQUEST: i32 = -32600;
pub const ERR_METHOD_NOT_FOUND: i32 = -32601;
pub const ERR_INVALID_PARAMS: i32 = -32602;
pub const ERR_ENGINE: i32 = -32000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub id: u64,
    pub result: Option<serde_json::Value>,
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventPush {
    pub event: EventEnvelope,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Response(RpcResponse),
    Push(EventPush),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_message_distinguishes_response_from_push() {
        let resp = r#"{"id":1,"result":{"ok":true},"error":null}"#;
        let push =
            r#"{"event":{"session_id":1,"seq":1,"event":{"type":"status","state":"running"}}}"#;
        assert!(matches!(
            serde_json::from_str::<ServerMessage>(resp).unwrap(),
            ServerMessage::Response(_)
        ));
        assert!(matches!(
            serde_json::from_str::<ServerMessage>(push).unwrap(),
            ServerMessage::Push(_)
        ));
    }

    #[test]
    fn request_defaults_params_to_null() {
        let req: RpcRequest = serde_json::from_str(r#"{"id":5,"method":"ping"}"#).unwrap();
        assert_eq!(req.method, "ping");
        assert!(req.params.is_null());
    }
}
