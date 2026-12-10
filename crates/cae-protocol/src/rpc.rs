//! JSON-RPC 2.0 envelopes and error codes.

use serde::{Deserialize, Serialize};

/// A JSON-RPC 2.0 request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcRequest {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

impl RpcRequest {
    pub fn new(id: u64, method: impl Into<String>, params: serde_json::Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            method: method.into(),
            params,
        }
    }
}

/// A JSON-RPC 2.0 success response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(id: u64, result: serde_json::Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Option<u64>, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
                data: None,
            }),
        }
    }
}

/// A JSON-RPC 2.0 error object.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data: Option<serde_json::Value>,
}

// Standard JSON-RPC codes.
pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;

// Application codes.
pub const UNAUTHORIZED: i32 = -32001;
pub const PROTOCOL_MISMATCH: i32 = -32002;
pub const STATE_CONFLICT: i32 = -32003;
pub const MODEL_NOT_FOUND: i32 = -32004;
pub const CAPABILITY_UNSUPPORTED: i32 = -32005;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trip() {
        let req = RpcRequest::new(7, "client.ping", serde_json::json!({"a": 1}));
        let json = serde_json::to_string(&req).unwrap();
        let back: RpcRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, req);
        assert_eq!(back.jsonrpc, "2.0");
    }

    #[test]
    fn ok_response_omits_error() {
        let res = RpcResponse::ok(1, serde_json::json!({"pong": true}));
        let json = serde_json::to_string(&res).unwrap();
        assert!(!json.contains("error"));
        let back: RpcResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, Some(1));
        assert!(back.error.is_none());
    }

    #[test]
    fn error_response_omits_result() {
        let res = RpcResponse::err(Some(2), UNAUTHORIZED, "bad token");
        let json = serde_json::to_string(&res).unwrap();
        assert!(!json.contains("\"result\""));
        let back: RpcResponse = serde_json::from_str(&json).unwrap();
        let err = back.error.unwrap();
        assert_eq!(err.code, UNAUTHORIZED);
    }

    #[test]
    fn response_without_id_deserializes() {
        let json = r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse"}}"#;
        let back: RpcResponse = serde_json::from_str(json).unwrap();
        assert_eq!(back.id, None);
    }
}
