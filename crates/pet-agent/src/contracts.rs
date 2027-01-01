use pet_core::VerificationClass;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationSpec {
    pub kind: VerificationKind,
    pub expected: Value,
    pub strict: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationKind {
    PostConditionReadback,
    SqliteRowExists,
    UserExplicitConfirm,
    CountdownCompleted,
    ProcessAliveCheck,
    SchemaOnlyRead,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationResult {
    pub passed: bool,
    pub class: VerificationClass,
    pub evidence: String,
    pub checked_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource {
    Audio,
    Overlay,
    WindowFocus,
    PetAction,
    SqliteWriter,
}

pub struct VerificationGate;
impl VerificationGate {
    pub fn accepts(spec: &VerificationSpec, result: &VerificationResult) -> bool {
        result.passed && !(spec.strict && result.class == VerificationClass::Unverifiable)
    }
}
