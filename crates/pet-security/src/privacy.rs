use crate::Redactor;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataClass {
    PresenceSummary,
    NormalMemory,
    LocalOnlyMemory,
    RestrictedMemory,
    Secrets,
    RawLogs,
    CameraOrWindowTitle,
    PttAudioBuffer,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivacyDecision {
    AllowAfterRedaction,
    Denied,
}

pub struct PrivacyGovernance;
impl PrivacyGovernance {
    /// LLM prompts only. PTT goes exclusively to a configured ASR endpoint.
    pub fn can_send_to_remote(data_class: DataClass, is_local_provider: bool) -> PrivacyDecision {
        use DataClass::*;
        match data_class {
            PresenceSummary | NormalMemory => PrivacyDecision::AllowAfterRedaction,
            LocalOnlyMemory if is_local_provider => PrivacyDecision::AllowAfterRedaction,
            LocalOnlyMemory | RestrictedMemory | Secrets | RawLogs | CameraOrWindowTitle
            | PttAudioBuffer => PrivacyDecision::Denied,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetentionPolicy {
    presence_days: u16,
    tool_days: u16,
    message_days: u16,
}
impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            presence_days: 90,
            tool_days: 90,
            message_days: 180,
        }
    }
}
impl RetentionPolicy {
    pub fn new(
        presence_days: u16,
        tool_days: u16,
        message_days: u16,
    ) -> Result<Self, &'static str> {
        if ![presence_days, tool_days, message_days]
            .iter()
            .all(|days| matches!(days, 30 | 90 | 180 | 365))
        {
            return Err("unsupported retention period");
        }
        Ok(Self {
            presence_days,
            tool_days,
            message_days,
        })
    }
    /// Exclusive cutoffs in milliseconds for presence, tool calls and messages.
    pub fn cutoffs(&self, now_ms: i64) -> [i64; 3] {
        [self.presence_days, self.tool_days, self.message_days]
            .map(|days| now_ms.saturating_sub(i64::from(days) * 86_400_000))
    }
}

/// Inspect text and decoded JSON/JSONL, including escaped keys and values.
pub fn validate_export_bundle_clean(serialized_text: &str) -> Result<(), &'static str> {
    let redactor = Redactor::default();
    let error = "sensitive data in export";
    if redactor.redact(serialized_text) != serialized_text {
        return Err(error);
    }
    let text = serialized_text.trim();
    if text.starts_with(['{', '[', '"']) && !text.starts_with("[REDACTED") {
        for value in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
            let v = value.map_err(|_| "invalid JSON export")?;
            if redactor.redact_json(&v) != v {
                return Err(error);
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WipeStep {
    StopTasks,
    Delete(&'static str),
    PurgeAppSecrets,
    RestartSetup,
}

#[derive(Debug)]
pub struct FactoryWipePlan(Vec<WipeStep>);
impl FactoryWipePlan {
    pub fn confirmed(
        confirmation: &str,
        delete_pets: bool,
        delete_skills: bool,
    ) -> Result<Self, &'static str> {
        use WipeStep::*;
        if confirmation != "DELETE" {
            return Err("confirmation required");
        }
        let mut steps = vec![
            StopTasks,
            Delete("data/memory.db*"),
            Delete("backups/"),
            Delete("logs/"),
            Delete("diagnostics/"),
            Delete("config/"),
            PurgeAppSecrets,
        ];
        if delete_pets {
            steps.push(Delete("packs/pets/"))
        }
        if delete_skills {
            steps.push(Delete("skills/"))
        }
        steps.push(RestartSetup);
        Ok(Self(steps))
    }
    pub fn steps(&self) -> &[WipeStep] {
        &self.0
    }
}
