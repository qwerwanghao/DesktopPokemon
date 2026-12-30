use pet_platform::{PlatformError, SecretBackend, SECRET_PREFIX};
use std::{fmt, sync::Arc};
use zeroize::Zeroizing;

/// Intentionally no serialization or implicit conversion to plaintext.
pub struct Secret(Zeroizing<Vec<u8>>);
impl Secret {
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
    fn hint(&self) -> String {
        let bytes = self.expose();
        if bytes.len() > 4 && bytes.iter().all(u8::is_ascii_graphic) {
            format!("****{}", String::from_utf8_lossy(&bytes[bytes.len() - 4..]))
        } else {
            "****".into()
        }
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED_SECRET]")
    }
}
impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

pub struct SecretStore(Arc<dyn SecretBackend>);
impl SecretStore {
    pub fn new(backend: Arc<dyn SecretBackend>) -> Self {
        Self(backend)
    }

    /// Provider and kind follow Windows' case-insensitive credential naming.
    pub fn target(provider: &str, kind: &str) -> Result<String, PlatformError> {
        for part in [provider, kind] {
            if part.is_empty()
                || part == "."
                || part.contains("..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            {
                return Err(PlatformError::OsFailure("invalid secret identifier".into()));
            }
        }
        Ok(format!("{SECRET_PREFIX}{provider}/{kind}"))
    }
    pub fn set_secret(
        &self,
        provider: &str,
        kind: &str,
        value: &[u8],
    ) -> Result<(), PlatformError> {
        self.0.write_secret(&Self::target(provider, kind)?, value)
    }
    pub fn get_secret(&self, provider: &str, kind: &str) -> Result<Option<Secret>, PlatformError> {
        Ok(self
            .0
            .read_secret(&Self::target(provider, kind)?)?
            .map(|bytes| Secret(Zeroizing::new(bytes))))
    }
    pub fn delete_secret(&self, provider: &str, kind: &str) -> Result<bool, PlatformError> {
        self.0.delete_secret(&Self::target(provider, kind)?)
    }
    pub fn secret_hint(&self, provider: &str, kind: &str) -> Result<Option<String>, PlatformError> {
        Ok(self.get_secret(provider, kind)?.map(|s| s.hint()))
    }
    /// Call after stopping writers. A partial purge is retryable, never reported as success.
    pub fn purge_all_app_secrets(&self) -> Result<usize, PlatformError> {
        let mut count = 0;
        for name in self.0.list_secret_targets(SECRET_PREFIX)? {
            if !name.starts_with(SECRET_PREFIX) {
                return Err(PlatformError::OsFailure("invalid secret namespace".into()));
            }
            count += usize::from(self.0.delete_secret(&name)?);
        }
        if !self.0.list_secret_targets(SECRET_PREFIX)?.is_empty() {
            return Err(PlatformError::OsFailure(
                "incomplete credential purge".into(),
            ));
        }
        Ok(count)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn secrets_are_scoped_masked_and_purged() -> Result<(), PlatformError> {
        let store = SecretStore::new(Arc::new(pet_platform::InMemorySecretBackend::default()));
        for invalid in [
            "", ".", "..", "a..b", "a/b", "a\\b", "\0", "x\n", "*", "x y",
        ] {
            assert!(store.set_secret(invalid, "key", b"v").is_err());
            assert!(store.get_secret("x", invalid).is_err());
            assert!(store.delete_secret("x", invalid).is_err());
        }
        assert_eq!(
            SecretStore::target("a.b-c", "api_key")?,
            "DesktopPokemonPet/a.b-c/api_key"
        );
        store.set_secret("a", "key", b"privateabcd")?;
        let secret = store.get_secret("a", "key")?.unwrap();
        assert_eq!(secret.expose(), b"privateabcd");
        assert_eq!(
            format!("{secret:?} {secret}"),
            "[REDACTED_SECRET] [REDACTED_SECRET]"
        );
        assert_eq!(store.secret_hint("a", "key")?.as_deref(), Some("****abcd"));
        store.set_secret("b", "key", b"abcd")?;
        assert_eq!(store.secret_hint("b", "key")?.as_deref(), Some("****"));
        assert_eq!(store.purge_all_app_secrets()?, 2);
        assert_eq!(store.purge_all_app_secrets()?, 0);
        assert!(store.get_secret("a", "key")?.is_none());
        Ok(())
    }
}
