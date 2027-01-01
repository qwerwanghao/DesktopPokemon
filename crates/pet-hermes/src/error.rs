//! Error types for `pet-hermes`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// JSON-RPC 2.0 "Method not found" code (`tui_gateway/server.py`, `gateway/session_controls.py`).
pub const JSON_RPC_METHOD_NOT_FOUND: i32 = -32601;
/// JSON-RPC 2.0 "Invalid params" code.
pub const JSON_RPC_INVALID_PARAMS: i32 = -32602;
/// JSON-RPC 2.0 "Internal error" code.
pub const JSON_RPC_INTERNAL_ERROR: i32 = -32603;
/// JSON-RPC 2.0 "Parse error" code.
pub const JSON_RPC_PARSE_ERROR: i32 = -32700;
/// Hermes gateway "not found / profile unavailable" error code.
pub const HERMES_NOT_FOUND_CODE: i32 = 4064;
/// Hermes gateway "already exists" error code (e.g. `mcp.servers.add`).
pub const HERMES_ALREADY_EXISTS_CODE: i32 = 4090;

/// Structured JSON-RPC error returned by a Hermes gateway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl RpcError {
    /// Extract the bounded `data.reason` field when present.
    pub fn reason(&self) -> Option<&str> {
        self.data
            .as_ref()
            .and_then(|v| v.get("reason"))
            .and_then(|v| v.as_str())
    }

    /// True when the gateway answered `-32601` or `reason == "unknown_method"`.
    pub fn is_method_not_found(&self) -> bool {
        self.code == JSON_RPC_METHOD_NOT_FOUND || self.reason() == Some("unknown_method")
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(reason) = self.reason() {
            write!(f, "RPC error {} ({reason}): {}", self.code, self.message)
        } else {
            write!(f, "RPC error {}: {}", self.code, self.message)
        }
    }
}

/// Top-level error type returned by `pet-hermes` operations.
#[derive(Debug, Error)]
pub enum HermesError {
    #[error("hermes binary not found: {0}")]
    BinaryNotFound(String),

    #[error("invalid profile name: {0}")]
    InvalidProfileName(String),

    #[error("invalid secret or ticket: {0}")]
    InvalidSecret(String),

    #[error("invalid gateway URL: {0}")]
    InvalidUrl(String),

    #[error("hermes command failed (exit {exit_code:?}): {message}")]
    CommandFailed {
        exit_code: Option<i32>,
        message: String,
    },

    #[error("hermes command timed out after {timeout_secs}s: {command}")]
    CommandTimeout { command: String, timeout_secs: u64 },

    #[error("gateway attach refused (state={state}, reason={reason_code:?}): {message}")]
    AttachRefused {
        state: String,
        reason_code: Option<String>,
        detail: Option<String>,
        message: String,
        exit_code: Option<i32>,
    },

    #[error("websocket protocol mismatch: expected {expected}, got {actual:?}")]
    ProtocolMismatch {
        expected: String,
        actual: Option<String>,
    },

    #[error("websocket transport error: {0}")]
    Transport(String),

    #[error("gateway is not connected")]
    NotConnected,

    #[error("gateway disconnected: {0}")]
    Disconnected(String),

    #[error("RPC timed out after {timeout_ms}ms: {method}")]
    RpcTimeout { method: String, timeout_ms: u64 },

    #[error("{0}")]
    Rpc(RpcError),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("path traversal or symlink escape rejected: {0}")]
    PathTraversal(String),

    #[error("invalid profile path: {0}")]
    InvalidProfilePath(String),

    #[error("content exceeds maximum size ({actual} > {max} bytes)")]
    ContentTooLarge { actual: usize, max: usize },

    #[error("MCP bridge error: {0}")]
    McpBridge(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
