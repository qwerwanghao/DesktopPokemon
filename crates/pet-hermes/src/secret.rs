//! Redacted secret wrappers whose `Debug`/`Display` always print `[REDACTED]`
//! and whose memory is zeroized on drop. Neither type implements `Serialize`.

use crate::error::HermesError;
use std::fmt;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Marker emitted by `Debug` and `Display` for all redacted values.
pub const REDACTED_LABEL: &str = "[REDACTED]";

/// General-purpose redacted secret (Bearer tokens, sudo/secret responses).
///
/// Intentionally does NOT implement `Serialize` so secrets cannot be accidentally
/// logged or written to JSON/disk.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct RedactedSecret {
    inner: String,
}

impl RedactedSecret {
    /// Create a redacted secret from any string (empty string allowed for declined prompts).
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            inner: value.into(),
        }
    }

    /// Create a non-empty redacted secret (rejecting blank or control-character tokens).
    pub fn new_token(value: impl Into<String>) -> Result<Self, HermesError> {
        let s = value.into();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(HermesError::InvalidSecret("token cannot be empty".into()));
        }
        if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(HermesError::InvalidSecret(
                "token contains invalid control or whitespace characters".into(),
            ));
        }
        Ok(Self {
            inner: trimmed.to_string(),
        })
    }

    /// Generate a cryptographically random 256-bit hex Bearer token.
    pub fn generate_random_hex_token() -> Result<Self, HermesError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| HermesError::InvalidSecret(format!("CSPRNG failed: {e}")))?;
        let mut hex = String::with_capacity(64);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{b:02x}");
        }
        bytes.zeroize();
        Ok(Self { inner: hex })
    }

    /// Expose the raw secret strictly at the transport boundary.
    pub fn expose(&self) -> &str {
        &self.inner
    }

    /// True if empty.
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Constant-time comparison against a candidate string.
    pub fn ct_eq(&self, candidate: &str) -> bool {
        constant_time_eq(self.inner.as_bytes(), candidate.as_bytes())
    }
}

impl fmt::Debug for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_LABEL)
    }
}

impl fmt::Display for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_LABEL)
    }
}

/// Single-use Hermes gateway session ticket returned by `hermes gateway attach --json`.
///
/// SECURITY INVARIANT:
/// - `Debug` and `Display` ALWAYS print `[REDACTED]`.
/// - Does NOT implement `Serialize`.
/// - Underlying bytes are zeroized on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct RedactedTicket {
    inner: String,
}

impl RedactedTicket {
    /// Construct a validated ticket (non-empty, safe for `Sec-WebSocket-Protocol`).
    pub fn new(value: impl Into<String>) -> Result<Self, HermesError> {
        let raw = value.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(HermesError::InvalidSecret("ticket cannot be empty".into()));
        }
        if trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == ',' || c == ';')
        {
            return Err(HermesError::InvalidSecret(
                "ticket contains disallowed HTTP header characters".into(),
            ));
        }
        Ok(Self {
            inner: trimmed.to_string(),
        })
    }

    /// Expose the raw ticket strictly when constructing the WebSocket handshake header.
    pub fn expose(&self) -> &str {
        &self.inner
    }
}

impl fmt::Debug for RedactedTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_LABEL)
    }
}

impl fmt::Display for RedactedTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_LABEL)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff: u8 = if a.len() == b.len() { 0 } else { 1 };
    for i in 0..max_len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_ticket_never_leaks_in_debug_or_display() {
        let ticket = RedactedTicket::new("super-secret-ticket-987654321").expect("valid ticket");
        assert_eq!(format!("{ticket}"), "[REDACTED]");
        assert_eq!(format!("{ticket:?}"), "[REDACTED]");
        assert!(!format!("{ticket:?}").contains("super-secret"));
        assert!(!format!("{ticket}").contains("987654321"));
        assert_eq!(ticket.expose(), "super-secret-ticket-987654321");
    }

    #[test]
    fn redacted_secret_never_leaks_and_ct_eq_works() {
        let secret = RedactedSecret::generate_random_hex_token().expect("token");
        assert_eq!(secret.expose().len(), 64);
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert!(secret.ct_eq(secret.expose()));
        assert!(!secret.ct_eq("wrong-token"));
    }

    #[test]
    fn ticket_rejects_control_or_empty() {
        assert!(RedactedTicket::new("").is_err());
        assert!(RedactedTicket::new("   ").is_err());
        assert!(RedactedTicket::new("bad\r\nheader").is_err());
        assert!(RedactedTicket::new("bad,comma").is_err());
    }
}
