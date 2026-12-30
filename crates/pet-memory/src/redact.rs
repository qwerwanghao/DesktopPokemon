use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub trait TextRedactor: Send + Sync {
    fn redact(&self, input: &str) -> String;
}

pub struct DefaultSecretRedactor;

impl TextRedactor for DefaultSecretRedactor {
    fn redact(&self, input: &str) -> String {
        static SECRET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?-u:\b)(?:sk-|AIza|ghp_|xoxb-|AKIA|bearer\s+)[a-z0-9_./+=~-]+")
                .unwrap()
        });
        static PARAM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)(\b(?:key|token|password|secret|api_key)=)[^&\s#"'<>]+"#).unwrap()
        });
        static USER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)([a-z]:[\\/]+users[\\/]+)[^\\/\r\n"<>:|?*]+"#).unwrap()
        });
        let s = SECRET.replace_all(input, "[REDACTED_SECRET]");
        let s = PARAM.replace_all(&s, "$1[REDACTED]");
        USER.replace_all(&s, "$1<USER>").into_owned()
    }
}

// Redact values before JSON encoding so quoting, escapes and field names
// cannot turn a secret into a malformed or partially redacted JSON string.
pub(crate) fn json(value: &Value, r: &dyn TextRedactor) -> Value {
    match value {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let sanitized = match k.to_ascii_lowercase().as_str() {
                        "authorization" | "key" | "api_key" | "token" | "password" | "secret"
                        | "access_token" => Value::from("[REDACTED]"),
                        _ => json(v, r),
                    };
                    (r.redact(k), sanitized)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|v| json(v, r)).collect()),
        Value::String(s) => Value::String(r.redact(s)),
        other => other.clone(),
    }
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
