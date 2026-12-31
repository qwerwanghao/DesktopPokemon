//! [V1-Must] Only application-owned generic credentials. Treat returned bytes as
//! sensitive and zeroize them on drop. OS target names are case insensitive.
use crate::PlatformError;

pub const SECRET_PREFIX: &str = "DesktopPokemon/";
#[cfg(windows)]
pub(crate) const LEGACY_SECRET_PREFIX: &str = concat!("DesktopPokemon", "Pet/");

pub trait SecretBackend: Send + Sync {
    fn write_secret(&self, target: &str, secret: &[u8]) -> Result<(), PlatformError>;
    fn read_secret(&self, target: &str) -> Result<Option<Vec<u8>>, PlatformError>;
    fn delete_secret(&self, target: &str) -> Result<bool, PlatformError>;
    fn list_secret_targets(&self, prefix: &str) -> Result<Vec<String>, PlatformError>;
}

// A trailing separator (including the namespace root) is legal only for listing.
// One segment is needed for the session-only M1 smoke probe.
pub(crate) fn validate_target(target: &str, prefix: bool) -> Result<(), PlatformError> {
    let invalid = || PlatformError::OsFailure("invalid credential target".into());
    let rest = target.strip_prefix(SECRET_PREFIX).ok_or_else(invalid)?;
    if prefix && rest.is_empty() {
        return Ok(());
    }
    let path = if prefix {
        rest.strip_suffix('/').unwrap_or(rest)
    } else {
        rest
    };
    if target.len() > 32767
        || path.contains("..")
        || path.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
        })
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn validate_write(target: &str, secret: &[u8]) -> Result<(), PlatformError> {
    validate_target(target, false)?;
    // CRED_MAX_CREDENTIAL_BLOB_SIZE
    if secret.is_empty() || secret.len() > 2560 {
        return Err(PlatformError::OsFailure("invalid credential size".into()));
    }
    Ok(())
}

#[cfg(any(test, target_os = "linux"))]
pub use memory::InMemorySecretBackend;

#[cfg(any(test, target_os = "linux"))]
mod memory {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{Mutex, MutexGuard},
    };
    use zeroize::Zeroizing;

    type Entries = BTreeMap<String, (String, Zeroizing<Vec<u8>>)>;
    /// Linux development and tests only. No encryption or persistence.
    #[derive(Default)]
    pub struct InMemorySecretBackend(Mutex<Entries>);

    impl InMemorySecretBackend {
        fn entries(&self) -> Result<MutexGuard<'_, Entries>, PlatformError> {
            self.0
                .lock()
                .map_err(|_| PlatformError::OsFailure("credential lock poisoned".into()))
        }
    }
    impl SecretBackend for InMemorySecretBackend {
        fn write_secret(&self, target: &str, secret: &[u8]) -> Result<(), PlatformError> {
            validate_write(target, secret)?;
            self.entries()?.insert(
                target.to_ascii_lowercase(),
                (target.into(), Zeroizing::new(secret.to_vec())),
            );
            Ok(())
        }
        fn read_secret(&self, target: &str) -> Result<Option<Vec<u8>>, PlatformError> {
            validate_target(target, false)?;
            Ok(self
                .entries()?
                .get(&target.to_ascii_lowercase())
                .map(|(_, v)| v.to_vec()))
        }
        fn delete_secret(&self, target: &str) -> Result<bool, PlatformError> {
            validate_target(target, false)?;
            Ok(self
                .entries()?
                .remove(&target.to_ascii_lowercase())
                .is_some())
        }
        fn list_secret_targets(&self, prefix: &str) -> Result<Vec<String>, PlatformError> {
            validate_target(prefix, true)?;
            let prefix = prefix.to_ascii_lowercase();
            Ok(self
                .entries()?
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix))
                .map(|(_, (name, _))| name.clone())
                .collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn namespace_and_crud() -> Result<(), PlatformError> {
        let store = InMemorySecretBackend::default();
        for bad in [
            "",
            "other/app",
            "DesktopPokemon",
            "desktoppokemon/x",
            "DesktopPokemonX/a",
            "DesktopPokemon//",
            "DesktopPokemon/../x",
            "DesktopPokemon/a\\b",
            "DesktopPokemon/a\0b",
            "DesktopPokemon/a\n",
            "DesktopPokemon/*",
        ] {
            assert!(store.write_secret(bad, b"x").is_err());
            assert!(store.read_secret(bad).is_err());
            assert!(store.delete_secret(bad).is_err());
            assert!(store.list_secret_targets(bad).is_err());
        }
        assert!(store.read_secret(SECRET_PREFIX).is_err());
        let target = "DesktopPokemon/a/key";
        assert!(store.write_secret(target, &[0; 2561]).is_err());
        store.write_secret(target, b"x")?;
        store.write_secret(target, b"y")?;
        store.write_secret("DesktopPokemon/ab/key", b"z")?;
        assert_eq!(store.list_secret_targets("DesktopPokemon/a/")?, [target]);
        assert_eq!(store.read_secret("DesktopPokemon/A/KEY")?, Some(vec![b'y']));
        assert!(store.delete_secret(target)?);
        assert!(!store.delete_secret(target)?);
        assert_eq!(store.read_secret(target)?, None);
        assert_eq!(store.list_secret_targets(SECRET_PREFIX)?.len(), 1);
        Ok(())
    }
}
