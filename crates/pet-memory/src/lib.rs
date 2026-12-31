//! [V1-Must] Synchronous SQLite repositories. Run blocking work off the UI thread.
//! Only expose scoped search and sandbox queries to the Agent after gateway evaluation.
//! The remaining APIs (including export and restore) are trusted host operations.

mod engine;
mod memory;
mod redact;
mod repositories;
mod sandbox;
mod security;
pub use security::PruneReport;
pub mod semantic;
pub mod soul;

pub use engine::{
    latest_pending_volume_snapshot, restore_database, restore_database_with_migrations, MemoryDb,
    MigrationStep,
};
pub use memory::*;
pub use redact::{DefaultSecretRedactor, TextRedactor};
pub use repositories::*;
pub use sandbox::{sandbox_schema_prompt, SandboxCallerScope, SandboxQueryResult};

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
    #[error("SQL rejected by sandbox")]
    QueryRejected,
    #[error("SQL execution timed out")]
    Timeout,
    #[error("file watcher: {0}")]
    Watch(#[from] notify::Error),
    #[error("soul frontmatter: {0}")]
    Yaml(#[from] serde_yaml_ng::Error),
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
