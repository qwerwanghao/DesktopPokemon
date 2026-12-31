//! [V1-Must] The transport is private: tools/call is reachable only after gateway evaluation.

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[
    pet_core::CRATE_NAME,
    pet_security::CRATE_NAME,
    pet_platform::CRATE_NAME,
];

mod transport;
use pet_core::{InterventionMode, RiskLevel};
use pet_security::{
    mcp_tool_default_risk, PermissionDecision, PermissionGateway, PermissionRequest,
    PermissionSource, SecretStore,
};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;
use transport::Transport;
pub use transport::{HttpAuth, StdioConfig};
use McpError::*;

const LIMIT: usize = 512 * 1024;
const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const BACKOFF: [u64; 4] = [1, 2, 5, 15];

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum McpError {
    #[error("invalid MCP configuration")]
    Configuration,
    #[error("invalid or colliding MCP name")]
    Namespace,
    #[error("MCP credential unavailable")]
    Credential,
    #[error("server disconnected")]
    Disconnected,
    #[error("reconnect circuit open")]
    CircuitOpen,
    #[error("incompatible protocol version")]
    Version,
    #[error("invalid MCP response")]
    Protocol,
    #[error("JSON-RPC error")]
    Rpc,
    #[error("MCP HTTP status {0}")]
    Status(u16),
    #[error("response exceeds limit")]
    Overflow,
    #[error("invalid tool schema or arguments")]
    Schema,
    #[error("MCP permission denied or approval required")]
    Permission(Box<PermissionDecision>),
    #[error("MCP operation cancelled")]
    Cancelled,
    #[error("MCP operation timed out")]
    Timeout,
}

#[derive(Default)]
pub struct Review {
    pub server_reviewed: bool,
    /// Host-verified local names, never derived from server hints alone.
    pub read_only: HashSet<String>,
    /// IDs already registered by the host, including built-ins and other servers.
    pub reserved_ids: HashSet<String>,
}

pub struct Tool {
    pub id: String,
    pub input_schema: Value,
    pub risk: RiskLevel,
    name: String,
    validator: jsonschema::Validator,
    read_only: Option<bool>,
}
#[derive(Serialize)]
pub struct UntrustedToolOutput {
    pub untrusted_tool_output: Value,
    pub truncated: bool,
}
impl std::fmt::Debug for UntrustedToolOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UntrustedToolOutput")
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}
impl UntrustedToolOutput {
    /// Serialize as a data message, never as system instructions. Escape even
    /// nested attempts to close the untrusted data delimiter.
    pub fn prompt_data(&self) -> String {
        let json = json!(self)
            .to_string()
            .replace('<', "\\u003c")
            .replace('>', "\\u003e");
        format!("<untrusted_tool_output>{json}</untrusted_tool_output>")
    }
}

pub struct McpClient<'a> {
    server: String,
    review: Review,
    gateway: PermissionGateway<'a>,
    transport: Transport,
    version: Option<&'static str>,
    next_id: u64,
    tools: HashMap<String, Tool>,
    failures: usize,
    timeout: Duration,
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
impl<'a> McpClient<'a> {
    pub fn stdio(
        server: &str,
        config: StdioConfig,
        review: Review,
        gateway: PermissionGateway<'a>,
    ) -> Result<Self, McpError> {
        Self::new(
            server,
            Transport::Stdio {
                config,
                session: None,
            },
            review,
            gateway,
        )
    }
    /// Store bearer credentials under (server, "bearer"), or custom X- headers
    /// under (server, lowercase header name).
    pub fn streamable_http(
        server: &str,
        url: &str,
        auth: Option<(Arc<SecretStore>, HttpAuth)>,
        review: Review,
        gateway: PermissionGateway<'a>,
    ) -> Result<Self, McpError> {
        Self::new(server, Transport::http(url, auth)?, review, gateway)
    }
    fn new(
        server: &str,
        transport: Transport,
        review: Review,
        gateway: PermissionGateway<'a>,
    ) -> Result<Self, McpError> {
        if !valid_name(server) {
            return Err(Namespace);
        }
        Ok(Self {
            server: server.into(),
            transport,
            review,
            gateway,
            version: None,
            next_id: 0,
            tools: HashMap::new(),
            failures: 0,
            timeout: Duration::from_secs(15),
        })
    }
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }
    pub fn tools(&self) -> impl Iterator<Item = &Tool> {
        self.tools.values().filter(|_| self.version.is_some())
    }
    pub fn version(&self) -> Option<&str> {
        self.version
    }
    pub async fn shutdown(&mut self) -> Result<(), McpError> {
        self.tools.clear();
        let version = self.version.take();
        tokio::time::timeout(self.timeout, self.transport.shutdown(&self.server, version))
            .await
            .map_err(|_| Timeout)?
    }
    fn reset(&mut self) {
        self.version = None;
        self.tools.clear();
        self.transport.reset();
    }
    async fn rpc(
        &mut self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, McpError> {
        let mut msg = json!({"jsonrpc":"2.0","method":method,"params":params});
        if method != "notifications/initialized" {
            self.next_id += 1;
            msg["id"] = self.next_id.into();
        }
        // Only restore the negotiated version after a complete transaction.
        let version = self.version.take();
        let result = tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(Cancelled),
            res=tokio::time::timeout(self.timeout,self.transport.exchange(&self.server,version,msg))=>res.unwrap_or(Err(Timeout)),
        };
        if result.is_ok() {
            self.version = version;
        } else {
            self.reset();
        }
        result
    }

    /// Retry discovery only. Never replay a tools/call whose outcome is unknown.
    pub async fn initialize(&mut self, cancel: CancellationToken) -> Result<(), McpError> {
        if !self.review.server_reviewed {
            return Err(Permission(Box::new(PermissionDecision::Denied {
                reason: pet_security::Reason::UnreviewedServer,
            })));
        }
        if self.version.is_some() {
            return Ok(());
        }
        self.reset();
        loop {
            if self.failures > 0 {
                let delay = *BACKOFF.get(self.failures - 1).ok_or(CircuitOpen)?;
                tokio::select! {
                    _=cancel.cancelled()=>return Err(Cancelled),
                    _=tokio::time::sleep(Duration::from_secs(delay))=>{}
                }
            }
            match self.discover(&cancel).await {
                Ok(()) => {
                    self.failures = 0;
                    return Ok(());
                }
                Err(err) => {
                    self.reset();
                    if err != Disconnected {
                        return Err(err);
                    }
                    self.failures += 1;
                }
            }
        }
    }
    async fn discover(&mut self, cancel: &CancellationToken) -> Result<(), McpError> {
        let init = json!({
            "protocolVersion":VERSIONS[0],
            "capabilities":{},
            "clientInfo":{"name":"DesktopPokemonPet","version":env!("CARGO_PKG_VERSION")}
        });
        let hello = self.rpc("initialize", init, cancel).await?;
        self.version = Some(
            VERSIONS
                .into_iter()
                .find(|v| hello["protocolVersion"] == *v)
                .ok_or(Version)?,
        );
        self.rpc("notifications/initialized", json!({}), cancel)
            .await?;
        let mut params = json!({});
        for _ in 0..32 {
            let page = self.rpc("tools/list", params, cancel).await?;
            for tool in page["tools"].as_array().ok_or(Protocol)? {
                self.register(tool)?;
            }
            match &page["nextCursor"] {
                Value::Null => return Ok(()),
                Value::String(cursor) => params = json!({"cursor":cursor}),
                _ => return Err(Protocol),
            }
        }
        Err(Overflow)
    }
    fn register(&mut self, t: &Value) -> Result<(), McpError> {
        let name = t["name"]
            .as_str()
            .filter(|s| valid_name(s))
            .ok_or(Namespace)?;
        let id = format!("mcp.{}.{name}", self.server);
        if self.tools.contains_key(&id) || self.review.reserved_ids.contains(&id) {
            return Err(Namespace);
        }
        let schema = &t["inputSchema"];
        if schema["type"] != "object" {
            return Err(Schema);
        }
        // No file/HTTP reference resolvers are compiled into jsonschema.
        let validator = jsonschema::validator_for(schema).map_err(|_| Schema)?;
        let read_only = t["annotations"]["readOnlyHint"].as_bool().filter(|_| {
            self.review.read_only.contains(name) && t["annotations"]["destructiveHint"] != true
        });
        let risk = mcp_tool_default_risk(read_only, self.review.server_reviewed);
        self.tools.insert(
            id.clone(),
            Tool {
                id,
                name: name.into(),
                input_schema: schema.clone(),
                risk,
                read_only,
                validator,
            },
        );
        Ok(())
    }

    fn authorize(
        &self,
        id: &str,
        args: &Value,
        approval: Option<pet_security::ApprovalPrompt>,
    ) -> Result<(), McpError> {
        let tool = self.tools.get(id);
        let read_only = tool.and_then(|t| t.read_only);
        // Bind narrow grants to the full arguments and reviewed schema. Arbitrary
        // argument text cannot alter the gateway's rule-pattern grammar.
        let scope = format!(
            "args-{}",
            hex::encode(Sha256::digest(
                json!([args, tool.map(|t| &t.input_schema)])
                    .to_string()
                    .as_bytes()
            ))
        );
        let decision = self.gateway.evaluate(&PermissionRequest {
            source: PermissionSource::Mcp,
            principal: &self.server,
            skill_trust: Default::default(),
            mcp_server_reviewed: self.review.server_reviewed,
            mcp_read_only: read_only,
            tool_id: id,
            target_scope: &scope,
            args,
            risk: mcp_tool_default_risk(read_only, self.review.server_reviewed),
            rung: Default::default(),
            mode: InterventionMode::Standard,
            custom: Default::default(),
            focus_or_fullscreen_dnd: false,
            now_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
        });
        if self.review.server_reviewed
            && tool.is_none()
            && !id
                .strip_prefix(&format!("mcp.{}.", self.server))
                .is_some_and(valid_name)
        {
            return Err(Namespace);
        }
        match decision {
            PermissionDecision::RequiresApproval(ref expected)
                if approval.as_ref() == Some(expected) =>
            {
                Ok(())
            }
            PermissionDecision::Allowed | PermissionDecision::ApprovedRule => Ok(()),
            d => Err(Permission(Box::new(d))),
        }
    }
    pub async fn invoke_tool(
        &mut self,
        id: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<UntrustedToolOutput, McpError> {
        self.invoke_checked(id, args, cancel, None).await
    }
    /// The caller must have consumed a one-shot host approval. Explicit
    /// denies still win. Do not honor approval across a schema change.
    pub async fn invoke_checked(
        &mut self,
        id: &str,
        args: Value,
        cancel: CancellationToken,
        approval: Option<pet_security::ApprovalPrompt>,
    ) -> Result<UntrustedToolOutput, McpError> {
        if self.review.server_reviewed && self.version.is_none() {
            self.initialize(cancel.clone()).await?;
        }
        self.authorize(id, &args, approval)?;
        let tool = self.tools.get(id).ok_or(Namespace)?;
        if !args.is_object() || !tool.validator.is_valid(&args) {
            return Err(Schema);
        }
        let params = json!({"name":tool.name,"arguments":args});
        match self.rpc("tools/call", params, &cancel).await {
            Ok(value) => Ok(UntrustedToolOutput {
                untrusted_tool_output: value,
                truncated: false,
            }),
            // A partial JSON-RPC envelope cannot be authenticated. Never pass
            // broken JSON to the model or report a successful tool execution.
            Err(Overflow) => Ok(UntrustedToolOutput {
                untrusted_tool_output: json!({"isError":true,"content":[{"type":"text","text":"Response exceeded 512 KiB"}]}),
                truncated: true,
            }),
            Err(Disconnected) => {
                self.failures += 1;
                Err(Disconnected)
            }
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-mcp");
    }
}
