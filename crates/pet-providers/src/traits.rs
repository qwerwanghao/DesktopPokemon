use async_trait::async_trait;
use pet_core::{BillingSource, ProviderId};
use pet_security::{DataClass, PrivacyDecision, PrivacyGovernance, Redactor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    NoneLocal,
    ApiKeyDpapi,
    LocalCliSession,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub supports_streaming: bool,
    pub supports_tool_calling: bool,
    pub supports_json_mode: bool,
    pub supports_vision: bool,
    /// Zero means model-specific / not advertised.
    pub max_context_tokens: u32,
    pub pure_inference_only: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderDescriptor {
    pub id: ProviderId,
    pub display_name: String,
    pub protocol: String,
    pub auth_mode: AuthMode,
    pub billing_source: BillingSource,
    pub subscription_scope_note: String,
    pub tos_compliance_note: String,
    pub capabilities: ProviderCapabilities,
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}
#[derive(Clone, Serialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    #[serde(skip)]
    pub class: DataClass,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
}
impl ChatMessage {
    pub fn new(role: MessageRole, content: impl Into<String>, class: DataClass) -> Self {
        Self {
            role,
            content: content.into(),
            class,
            tool_call_id: None,
            name: None,
            tool_calls: vec![],
        }
    }
}
#[derive(Clone, Serialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}
#[derive(Clone, Serialize, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}
#[derive(Clone, Serialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDefinition>,
    pub max_tokens: u32,
}
impl ChatRequest {
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            tools: vec![],
            max_tokens: 1024,
        }
    }
    pub(crate) fn validate(&self, local: bool) -> Result<(), ProviderError> {
        if self.messages.iter().any(|m| {
            PrivacyGovernance::can_send_to_remote(m.class, local) == PrivacyDecision::Denied
        }) {
            return Err(ProviderError::Privacy);
        }
        if self.model.is_empty()
            || self.max_tokens == 0
            || self.messages.is_empty()
            || Redactor::default().redact(&self.model) != self.model
        {
            return Err(ProviderError::Configuration);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}
#[derive(Clone, Default, PartialEq)]
pub struct ChatResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<TokenUsage>,
}
#[derive(Clone, PartialEq)]
pub enum StreamDelta {
    Text(String),
    ToolCall(ToolCall),
    Usage(TokenUsage),
}
pub type DeltaSink = Box<dyn FnMut(StreamDelta) + Send>;

// Even a 200 response can echo credentials. Never debug-print content.
impl std::fmt::Debug for ChatResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatResponse")
            .field("text_bytes", &self.text.len())
            .field("tool_count", &self.tool_calls.len())
            .field("usage", &self.usage)
            .finish()
    }
}
impl std::fmt::Debug for ToolCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolCall").finish_non_exhaustive()
    }
}
impl std::fmt::Debug for StreamDelta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(s) => f.debug_tuple("TextBytes").field(&s.len()).finish(),
            Self::ToolCall(t) => t.fmt(f),
            Self::Usage(u) => u.fmt(f),
        }
    }
}

/// Never carry raw URLs, prompts, subprocess output or upstream error bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("invalid provider configuration or sandbox policy")]
    Configuration,
    #[error("privacy policy denied this request")]
    Privacy,
    #[error("missing or invalid credential")]
    Credential,
    #[error("provider HTTP status {0}")]
    Http(u16),
    #[error("provider unavailable")]
    Transport,
    #[error("malformed or incomplete provider response")]
    Protocol,
    #[error("cancelled")]
    Cancelled,
    #[error("provider timeout")]
    Timeout,
    #[error("provider exceeded output limit")]
    OutputLimit,
    #[error("incompatible CLI version or flags, update it or use a verified template")]
    IncompatibleVersion,
    #[error("pure inference has not been verified")]
    Unverified,
    #[error("CLI execution failed")]
    Cli,
}
#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn descriptor(&self) -> &ProviderDescriptor;
    async fn health_check(&self, cancel: CancellationToken) -> Result<(), ProviderError>;
    async fn complete(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<ChatResponse, ProviderError>;
    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
        on_delta: DeltaSink,
    ) -> Result<ChatResponse, ProviderError>;
}
