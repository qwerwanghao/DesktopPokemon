use pet_security::Redactor;
use serde_json::Value;

pub trait TextRedactor: Send + Sync {
    fn redact(&self, input: &str) -> String;
}

impl TextRedactor for Redactor {
    fn redact(&self, input: &str) -> String {
        Redactor::redact(self, input)
    }
}

pub struct DefaultSecretRedactor;
impl TextRedactor for DefaultSecretRedactor {
    fn redact(&self, input: &str) -> String {
        Redactor::default().redact(input)
    }
}

pub(crate) fn json(value: &Value, r: &dyn TextRedactor) -> Value {
    Redactor::json_with(value, &|s| r.redact(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_secrets_and_usernames() {
        for token in [
            "sk-proj-0_a",
            "AIza123",
            "ghp_123",
            "xoxb-123-b",
            "AKIA123",
            "bEaReR a.b-c==",
        ] {
            assert_eq!(DefaultSecretRedactor.redact(token), "[REDACTED_SECRET]");
        }
        assert_eq!(
            DefaultSecretRedactor.redact(
                r"https://a?KEY=s&token=abc&password=a%20b&secret=abc C:\Users\王 小明\docs"
            ),
            r"https://a?KEY=[REDACTED]&token=[REDACTED]&password=[REDACTED]&secret=[REDACTED] C:\Users\<USER>\docs"
        );
    }
}
