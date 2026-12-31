use rusqlite::{
    backup::{Backup, StepResult},
    params, Connection, OpenFlags, Transaction, TransactionBehavior,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use uuid::Uuid;

use crate::{sha256, DefaultSecretRedactor, MemoryError, Result, TextRedactor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationStep {
    pub name: &'static str,
    pub sql: &'static str,
}

pub(crate) const MIGRATIONS: &[MigrationStep] = &[MigrationStep {
    name: "0001_init.sql",
    sql: include_str!("../../../migrations/0001_init.sql"),
}];

// Preserves compatibility with v0.1.0 databases created before the DesktopPokemon rename.
const LEGACY_V010_INIT_CHECKSUM_SHA256: &str =
    "e4a19b15aa7bfc050e3e9f686ed2d0069c3e63827df80fdc441298052d6654bf";

pub struct MemoryDb {
    pub(crate) path: PathBuf,
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
    pub(crate) sandbox: Mutex<()>,
    pub(crate) redactor: Arc<dyn TextRedactor>,
}

pub(crate) fn write_tx(c: &mut Connection) -> rusqlite::Result<Transaction<'_>> {
    c.transaction_with_behavior(TransactionBehavior::Immediate)
}

pub(crate) fn readonly(path: &Path) -> Result<Connection> {
    let c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    Ok(c)
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn backups(path: &Path) -> PathBuf {
    let dir = parent(path);
    if dir.ends_with("data") {
        parent(dir)
    } else {
        dir
    }
    .join("backups")
}

impl MemoryDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::with_redactor(path, Arc::new(DefaultSecretRedactor))
    }

    pub fn with_redactor(path: impl AsRef<Path>, redactor: Arc<dyn TextRedactor>) -> Result<Self> {
        Self::open_with_migrations(path, redactor, MIGRATIONS)
    }

    pub fn open_with_migrations(
        path: impl AsRef<Path>,
        redactor: Arc<dyn TextRedactor>,
        migrations: &[MigrationStep],
    ) -> Result<Self> {
        let path = std::path::absolute(path)?;
        fs::create_dir_all(parent(&path))?;
        let mut writer = Connection::open(&path)?;
        let nonempty = writer.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))? > 0;
        let applied = history(&writer, migrations)?;
        writer.execute_batch(
            "PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;
            PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16000;",
        )?;
        if applied < migrations.len() {
            if nonempty {
                let name = format!("pre-migrate-v{}", applied + 1);
                let mut dest = backups(&path).join(format!("{name}.db"));
                if dest.exists() {
                    dest = backups(&path).join(format!("{name}-{}.db", Uuid::now_v7()));
                }
                backup(&writer, &dest)?;
            }
            let tx = write_tx(&mut writer)?;
            for (i, step) in migrations.iter().enumerate().skip(applied) {
                tx.execute_batch(step.sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations(version,name,checksum_sha256,applied_at_ms)
                    VALUES(?1,?2,?3,CAST(unixepoch('subsec')*1000 AS INTEGER))",
                    params![i as i64 + 1, step.name, checksum(step.sql)],
                )?;
            }
            verified_schema(&tx, migrations)?;
            tx.commit()?;
        } else {
            verified_schema(&writer, migrations)?;
        }
        crate::memory::register_decay(&writer)?;
        let reader = Mutex::new(readonly(&path)?);
        Ok(Self {
            path,
            writer: Mutex::new(writer),
            reader,
            sandbox: Mutex::new(()),
            redactor,
        })
    }

    pub(crate) fn write(&self) -> Result<MutexGuard<'_, Connection>> {
        self.writer.lock().map_err(|_| MemoryError::Poisoned)
    }
    pub(crate) fn read(&self) -> Result<MutexGuard<'_, Connection>> {
        self.reader.lock().map_err(|_| MemoryError::Poisoned)
    }

    /// Terminal maintenance only. Drop both Windows file handles even when
    /// other host objects retain an Arc. Subsequent repository calls fail closed.
    pub fn close_for_wipe(&self) -> Result<()> {
        let _sandbox = self.sandbox.lock().map_err(|_| MemoryError::Poisoned)?;
        *self.read()? = Connection::open_in_memory()?;
        *self.write()? = Connection::open_in_memory()?;
        Ok(())
    }

    /// Explicit destinations are never overwritten or pruned.
    pub fn backup_database(&self, dest: impl AsRef<Path>) -> Result<()> {
        backup(&*self.write()?, dest.as_ref())
    }

    /// Scheduled backups only. A full disk budget never discards the last good copy.
    pub fn rolling_backup(&self, max_bytes: u64) -> Result<PathBuf> {
        let writer = self.write()?;
        let dir = backups(&self.path);
        let dest = dir.join(format!("rolling-{}.db", Uuid::now_v7()));
        backup(&writer, &dest)?;
        let mut list = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("rolling-"))
                .is_some_and(|s| Uuid::parse_str(s).is_ok())
                && path.extension().is_some_and(|e| e == "db")
                && sidecar(&path).is_file()
            {
                list.push(path);
            }
        }
        list.sort();
        let mut bytes = 0;
        for (i, path) in list.iter().rev().enumerate() {
            bytes += path.metadata()?.len() + sidecar(path).metadata()?.len();
            if bytes > max_bytes && i == 0 {
                fs::remove_file(&dest)?;
                fs::remove_file(sidecar(&dest))?;
                return Err(MemoryError::Invalid("backup exceeds disk budget"));
            }
            if i >= 10 || bytes > max_bytes {
                fs::remove_file(path)?;
                fs::remove_file(sidecar(path))?;
            }
        }
        Ok(dest)
    }
}

// The same repository may be checked out with CRLF on Windows.
fn checksum(sql: &str) -> String {
    sha256(sql.replace("\r\n", "\n"))
}

fn schema(c: &Connection) -> Result<BTreeMap<String, String>> {
    let mut stmt = c.prepare("SELECT name,sql FROM main.sqlite_schema WHERE sql IS NOT NULL")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?.to_ascii_lowercase(),
            r.get::<_, String>(1)?.replace("\r\n", "\n"),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn build_expected_schema(migrations: &[MigrationStep]) -> Result<BTreeMap<String, String>> {
    let reference = Connection::open_in_memory()?;
    for step in migrations {
        reference.execute_batch(step.sql)?;
    }
    schema(&reference)
}

// A valid migration ledger alone doesn't prove that the isolation views,
// triggers or FTS external content definitions are still intact.
pub(crate) fn verified_schema(
    c: &Connection,
    migrations: &[MigrationStep],
) -> Result<BTreeMap<String, String>> {
    let found = schema(c)?;
    let mismatch = if std::ptr::eq(migrations, MIGRATIONS) {
        static EXPECTED: OnceLock<BTreeMap<String, String>> = OnceLock::new();
        if EXPECTED.get().is_none() {
            let _ = EXPECTED.set(build_expected_schema(MIGRATIONS)?);
        }
        EXPECTED.get().is_none_or(|required| {
            required
                .iter()
                .any(|(name, sql)| found.get(name) != Some(sql))
        })
    } else {
        let required = build_expected_schema(migrations)?;
        required
            .iter()
            .any(|(name, sql)| found.get(name) != Some(sql))
    };
    if mismatch {
        return Err(MemoryError::MigrationMismatch(migrations.len() as i64));
    }
    Ok(found)
}

fn history(c: &Connection, migrations: &[MigrationStep]) -> Result<usize> {
    if !c.table_exists(None, "schema_migrations")? {
        return Ok(0);
    }
    let mut stmt =
        c.prepare("SELECT version,name,checksum_sha256 FROM schema_migrations ORDER BY version")?;
    let mut rows = stmt.query([])?;
    let mut applied = 0;
    while let Some(r) = rows.next()? {
        let version: i64 = r.get(0)?;
        if version > migrations.len() as i64 {
            return Err(MemoryError::SchemaTooNew(version));
        }
        let stored_checksum: String = r.get(2)?;
        let expected_checksum = checksum(migrations[applied].sql);
        let legacy_init_match = applied == 0
            && migrations[0].name == "0001_init.sql"
            && stored_checksum == LEGACY_V010_INIT_CHECKSUM_SHA256;
        if version != applied as i64 + 1
            || r.get::<_, String>(1)? != migrations[applied].name
            || (stored_checksum != expected_checksum && !legacy_init_match)
        {
            return Err(MemoryError::MigrationMismatch(version));
        }
        applied += 1;
    }
    Ok(applied)
}

fn sidecar(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sha256");
    name.into()
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut file = File::open(path)?;
    let mut buf = [0; 16384];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex::encode(hash.finalize()))
}

fn backup(c: &Connection, dest: &Path) -> Result<()> {
    let filename = dest
        .to_str()
        .ok_or(MemoryError::Invalid("backup path must be UTF-8"))?;
    fs::create_dir_all(parent(dest))?;
    File::create_new(dest)?;
    let result = (|| {
        c.execute("VACUUM INTO ?1", [filename])?;
        let hash = digest(dest)?;
        let mut file = File::create_new(sidecar(dest))?;
        writeln!(file, "{hash}")?;
        file.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(dest);
    }
    result
}

/// Run during maintenance with application writers stopped. SQLite's backup
/// transaction replaces the target atomically, including any WAL state.
/// Best-effort read-only lookup for crash-time volume restoration (safe without writer locks).
pub fn latest_pending_volume_snapshot(
    path: &Path,
    now_ms: i64,
    max_age_ms: i64,
) -> Option<serde_json::Value> {
    if !path.is_file() {
        return None;
    }
    let conn = readonly(path).ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(200));
    let cutoff = now_ms.saturating_sub(max_age_ms.max(0));
    let raw: String = conn
        .query_row(
            "SELECT before_state_json FROM intervention_snapshots \
             WHERE restored = 0 AND action_type = 'volume_adjust' \
             AND created_at_ms >= ?1 AND created_at_ms <= ?2 \
             ORDER BY created_at_ms DESC LIMIT 1",
            params![cutoff, now_ms],
            |r| r.get(0),
        )
        .ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn restore_database(
    backup_path: impl AsRef<Path>,
    target_path: impl AsRef<Path>,
) -> Result<()> {
    restore_database_with_migrations(backup_path, target_path, MIGRATIONS)
}

pub fn restore_database_with_migrations(
    backup_path: impl AsRef<Path>,
    target_path: impl AsRef<Path>,
    migrations: &[MigrationStep],
) -> Result<()> {
    let src = backup_path.as_ref();
    let target = target_path.as_ref();
    let expected = fs::read_to_string(sidecar(src))?;
    // Validate and open the exact same bytes. Never replay an adjacent,
    // unchecksummed -wal or a journal supplied with an external backup.
    fs::create_dir_all(parent(target))?;
    let dir = tempfile::tempdir_in(parent(target))?;
    let staged = dir.path().join("restore.db");
    std::io::copy(&mut File::open(src)?, &mut File::create_new(&staged)?)?;
    if digest(&staged)? != expected.trim() {
        return Err(MemoryError::InvalidBackup);
    }
    let source = readonly(&staged)?;
    let tx = source.unchecked_transaction()?;
    if tx.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
        || history(&tx, migrations)? != migrations.len()
    {
        return Err(MemoryError::InvalidBackup);
    }
    verified_schema(&tx, migrations)?;
    let mut dest = Connection::open(target)?;
    if dest.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))? > 0 {
        backup(
            &dest,
            &backups(target).join(format!("pre-restore-{}.db", Uuid::now_v7())),
        )?;
    }
    if Backup::new(&tx, &mut dest)?.step(-1)? != StepResult::Done {
        return Err(MemoryError::InvalidState);
    }
    drop(dest);
    MemoryDb::open_with_migrations(target, Arc::new(DefaultSecretRedactor), migrations)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writer_and_readonly_connections_have_distinct_policies() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = MemoryDb::open(dir.path().join("db"))?;
        let writer = db.write()?;
        let reader = db.read()?;
        for (sql, value) in [
            ("PRAGMA synchronous", 1),
            ("PRAGMA foreign_keys", 1),
            ("PRAGMA busy_timeout", 5000),
            ("PRAGMA temp_store", 2),
            ("PRAGMA cache_size", -16000),
            ("PRAGMA query_only", 0),
        ] {
            assert_eq!(writer.query_row(sql, [], |r| r.get::<_, i64>(0))?, value);
        }
        assert_eq!(
            reader.query_row("PRAGMA query_only", [], |r| r.get::<_, i64>(0))?,
            1
        );
        assert_eq!(
            reader.query_row("PRAGMA trusted_schema", [], |r| r.get::<_, i64>(0))?,
            0
        );
        assert!(reader.execute("DELETE FROM tasks", []).is_err());
        Ok(())
    }
}
