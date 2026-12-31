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
    validate_with_redactor(serialized_text, Redactor::default())
}

/// Stricter check for diagnostic JSON bundles: also rejects emails, phones, user profile paths,
/// and the active account name when formatted as a path segment.
pub fn validate_diagnostic_bundle_clean(serialized_text: &str) -> Result<(), &'static str> {
    validate_with_redactor(serialized_text, Redactor::diagnostic())?;
    check_diagnostic_paths_clean(serialized_text)
}

/// Stricter check for plain-text diagnostic logs (`[timestamp] ...`), skipping JSON syntax parsing.
pub fn validate_diagnostic_text_clean(text: &str) -> Result<(), &'static str> {
    let redactor = Redactor::diagnostic();
    if redactor.redact(text) != text {
        return Err("sensitive data in diagnostic log");
    }
    check_diagnostic_paths_clean(text)
}

fn check_diagnostic_paths_clean(serialized_text: &str) -> Result<(), &'static str> {
    use regex::Regex;
    use std::sync::LazyLock;

    static USER_PATH_FRAGMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:[a-z]:[\\/]+users[\\/]|users[\\/]|/(?:home|users)/)"#).unwrap()
    });
    if USER_PATH_FRAGMENT.is_match(serialized_text) {
        return Err("user path in diagnostic bundle");
    }

    for var in ["USER", "USERNAME"] {
        if let Ok(user) = std::env::var(var) {
            if user.len() >= 4
                && user
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                let pattern = format!(r#"(?i)[\\/]{}(?:[\\/\s"':]|$)"#, regex::escape(&user));
                if let Ok(re) = Regex::new(&pattern) {
                    if re.is_match(serialized_text) {
                        return Err("username path segment in diagnostic bundle");
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_with_redactor(serialized_text: &str, redactor: Redactor) -> Result<(), &'static str> {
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
