//! [Future] Contract only. No bundled runtime or process launcher.

use crate::{AppError, RiskLevel};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarToolDescriptor {
    /// Format: sidecar.<plugin>.<tool>
    pub namespaced_id: String,
    pub schema: Value,
    pub declared_risk: RiskLevel,
}

#[async_trait]
pub trait SidecarPluginBridge: Send + Sync {
    fn plugin_id(&self) -> &str;
    async fn health_check(&self) -> Result<(), AppError>;
    async fn list_tools(&self) -> Result<Vec<SidecarToolDescriptor>, AppError>;
    /// pet-agent must obtain PermissionGateway authorization before forwarding any call.
    async fn invoke_tool(
        &self,
        namespaced_id: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<Value, AppError>;
    async fn shutdown(&self) -> Result<(), AppError>;
}
