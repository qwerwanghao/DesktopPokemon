//! [V1-Must] Synchronous SQLite repositories. Run blocking work off the UI thread.
//! Schema 0001_init.sql is preserved verbatim for full backward compatibility with v0.4.0 databases.

pub mod dialogue;
mod engine;
mod redact;
mod repositories;
mod security;

pub use engine::{
    latest_pending_volume_snapshot, restore_database, restore_database_with_migrations, MemoryDb,
    MigrationStep,
};
pub use redact::{DefaultSecretRedactor, TextRedactor};
pub use repositories::*;
pub use security::PruneReport;

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME, pet_security::CRATE_NAME];

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("SQLite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("schema version {0} exceeds supported version")]
    SchemaTooNew(i64),
    #[error("invalid migration history or checksum at version {0}")]
    MigrationMismatch(i64),
    #[error("backup checksum or database integrity check failed")]
    InvalidBackup,
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    #[error("record missing or invalid state transition")]
    InvalidState,
    #[error("database lock poisoned")]
    Poisoned,
}

type Result<T> = std::result::Result<T, MemoryError>;

fn sha256(data: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(data))
}

fn changed(n: usize) -> Result<()> {
    if n == 1 {
        Ok(())
    } else {
        Err(MemoryError::InvalidState)
    }
}
