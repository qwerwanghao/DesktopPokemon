use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default)]
pub struct Redactor {
    diagnostics: bool,
}

impl Redactor {
    pub fn diagnostic() -> Self {
        Self { diagnostics: true }
    }

    pub fn redact(&self, input: &str) -> String {
        static SECRET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?-u:\b)(?:sk-|AIza|ghp_|xoxb-|AKIA|bearer[ \t]+)[a-z0-9_./+=~-]+")
                .unwrap()
        });
        // Messages can embed JSON fragments or TOML assignments. Match
        // quoted values including escaped quotes without consuming siblings.
        static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)((?-u:\b)(?:authorization|key|api_key|token|password|secret|access_token|x-api-key|refresh_token)["']?\s*[:=]\s*)(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')"#).unwrap()
        });
        static PARAM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)((?-u:\b)(?:key|token|password|secret|api_key|access_token)\s*=\s*)[^&\s#"'<>]+"#).unwrap()
        });
        static USER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)([a-z]:[\\/]+users[\\/]+)[^\\/\r\n"<>:|?*]+"#).unwrap()
        });
        static DIAG_WIN_USER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)[a-z]:[\\/]+users[\\/]+[^\\/\r\n"<>:|?*]+"#).unwrap()
        });
        static DIAG_UNIX_USER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"(?i)/(?:home|users)/[^/\r\n"'<>:|?*]+"#).unwrap());
        static EMAIL: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)[\w.%+-]+@[\w.-]+\.[a-z]{2,}").unwrap());
        static PHONE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:\+?\d{1,3}[-. ]?)?(?:\(\d{2,4}\)|\d{2,4})[-. ]?\d{3,4}[-. ]?\d{4}\b")
                .unwrap()
        });
        let s = SECRET.replace_all(input, "[REDACTED_SECRET]");
        let s = QUOTED.replace_all(&s, r#"$1"[REDACTED]""#);
        let s = PARAM.replace_all(&s, "$1[REDACTED]");
        if self.diagnostics {
            let s = DIAG_WIN_USER.replace_all(&s, "<USER_DIR>");
            let s = DIAG_UNIX_USER.replace_all(&s, "<USER_DIR>");
            let s = EMAIL.replace_all(&s, "[REDACTED_EMAIL]");
            PHONE.replace_all(&s, "[REDACTED_PHONE]").into_owned()
        } else {
            USER.replace_all(&s, "$1<USER>").into_owned()
        }
    }

    pub fn redact_json(&self, value: &Value) -> Value {
        Self::json_with(value, &|s| self.redact(s))
    }

    /// Preserve the host's additional text policy while sharing structured
    /// key filtering. Run before serialization, including for object names.
    pub fn json_with(value: &Value, redact: &dyn Fn(&str) -> String) -> Value {
        match value {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| {
                        let sanitized = match k.to_ascii_lowercase().as_str() {
                            "authorization" | "key" | "api_key" | "token" | "password"
                            | "secret" | "access_token" | "x-api-key" | "refresh_token" => {
                                Value::from("[REDACTED]")
                            }
                            _ => Self::json_with(v, redact),
                        };
                        (redact(k), sanitized)
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(|v| Self::json_with(v, redact)).collect()),
            Value::String(s) => Value::String(redact(s)),
            other => other.clone(),
        }
    }
}
