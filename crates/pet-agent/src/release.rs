//! [V1-Must] Release verification, update rollback markers, redacted logging, and diagnostic ZIPs.
use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use pet_memory::MemoryDb;
use pet_platform::VolumeSnapshot;
use pet_security::{validate_diagnostic_bundle_clean, validate_diagnostic_text_clean, Redactor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const PENDING_MARKER: &str = "pending-update.json";
const MAX_APP_LOG_DAYS_MS: i64 = 7 * 86_400_000;
const MAX_SECTION_BYTES: usize = 256 * 1024;
const MAX_CRASH_LOGS: usize = 20;
const MAX_DIAG_CRASH_LOGS: usize = 10;
const MAX_DIAG_ZIPS: usize = 10;
const MAX_VOLUME_SNAPSHOT_AGE_MS: i64 = 21_600_000;

#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error("更新包缺少 Ed25519 签名")]
    UnsignedUpdate,
    #[error("更新包签名验证失败: {0}")]
    InvalidSignature(String),
    #[error("更新包签名版本不匹配: announced={announced}, signed={signed:?}")]
    VersionMismatch {
        announced: String,
        signed: Option<String>,
    },
    #[error("更新源必须使用 HTTPS: {0}")]
    InsecureEndpoint(String),
    #[error("没有可回滚的待确认更新")]
    NoPendingUpdate,
    #[error("备份校验失败: {0}")]
    IntegrityFailed(String),
    #[error("I/O 错误: {0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Other(String),
}

pub fn validate_update_endpoints(endpoints: &[&str]) -> Result<(), ReleaseError> {
    if endpoints.is_empty() {
        return Err(ReleaseError::InsecureEndpoint("更新源列表为空".into()));
    }
    for url in endpoints {
        let trimmed = url.trim();
        if trimmed.is_empty() || !trimmed.starts_with("https://") {
            return Err(ReleaseError::InsecureEndpoint(trimmed.to_owned()));
        }
    }
    Ok(())
}

fn decode_b64_utf8(input: &str) -> Result<String, ReleaseError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(input.trim())
        .map_err(|e| ReleaseError::InvalidSignature(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| ReleaseError::InvalidSignature(e.to_string()))
}

fn extract_signed_version(trusted_comment: &str) -> Option<&str> {
    trusted_comment
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Verify an update artifact with minisign/Ed25519, optionally binding the signed version.
pub fn verify_update_signature(
    artifact_bytes: &[u8],
    signature_b64: &str,
    pubkey_b64: &str,
    announced_version: &str,
    require_signed_version: bool,
) -> Result<(), ReleaseError> {
    if signature_b64.trim().is_empty() {
        return Err(ReleaseError::UnsignedUpdate);
    }
    let pubkey_text = decode_b64_utf8(pubkey_b64)?;
    let sig_text = decode_b64_utf8(signature_b64)?;
    let pubkey = PublicKey::decode(&pubkey_text)
        .map_err(|e| ReleaseError::InvalidSignature(e.to_string()))?;
    let signature =
        Signature::decode(&sig_text).map_err(|e| ReleaseError::InvalidSignature(e.to_string()))?;
    pubkey
        .verify(artifact_bytes, &signature, true)
        .map_err(|e| ReleaseError::InvalidSignature(e.to_string()))?;

    let signed = extract_signed_version(signature.trusted_comment());
    match signed {
        None if require_signed_version => {
            return Err(ReleaseError::VersionMismatch {
                announced: announced_version.to_owned(),
                signed: None,
            });
        }
        Some(v) => {
            let norm_signed = v.trim_start_matches('v');
            let norm_announced = announced_version.trim().trim_start_matches('v');
            if norm_signed != norm_announced {
                return Err(ReleaseError::VersionMismatch {
                    announced: announced_version.to_owned(),
                    signed: Some(v.to_owned()),
                });
            }
        }
        None => {}
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpdateMarker {
    pub from_version: String,
    pub to_version: String,
    pub db_backup: String,
    pub config_backup_dir: Option<String>,
    pub failed_starts: u32,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpdateStatus {
    pub from_version: String,
    pub to_version: String,
    pub failed_starts: u32,
    pub rollback_recommended: bool,
    pub created_at_ms: i64,
}

impl From<&PendingUpdateMarker> for PendingUpdateStatus {
    fn from(m: &PendingUpdateMarker) -> Self {
        Self {
            from_version: m.from_version.clone(),
            to_version: m.to_version.clone(),
            failed_starts: m.failed_starts,
            rollback_recommended: m.failed_starts >= 2,
            created_at_ms: m.created_at_ms,
        }
    }
}

fn marker_path(root: &Path) -> PathBuf {
    root.join("backups").join(PENDING_MARKER)
}

fn valid_single_segment(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '\0'])
        && Path::new(name).components().count() == 1
}

fn sha256_file(path: &Path) -> Result<String, ReleaseError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16384];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), ReleaseError> {
    let parent = path
        .parent()
        .ok_or_else(|| ReleaseError::Other("目标路径无效".into()))?;
    fs::create_dir_all(parent)?;
    let tmp = path.with_extension(format!("{}.tmp", crate::uid()));
    let result = (|| -> io::Result<()> {
        let mut f = File::create_new(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(result?)
}

fn sidecar_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sha256");
    name.into()
}

fn verify_file_checksum(path: &Path) -> Result<(), ReleaseError> {
    let expected = fs::read_to_string(sidecar_path(path))
        .map_err(|e| ReleaseError::IntegrityFailed(format!("缺少校验文件: {e}")))?;
    let actual = sha256_file(path)
        .map_err(|e| ReleaseError::IntegrityFailed(format!("无法读取备份文件: {e}")))?;
    if actual != expected.trim() {
        return Err(ReleaseError::IntegrityFailed("SHA-256 校验不匹配".into()));
    }
    Ok(())
}

pub fn read_pending_marker(root: &Path) -> Result<Option<PendingUpdateMarker>, ReleaseError> {
    let path = marker_path(root);
    if !path.try_exists()? {
        return Ok(None);
    }
    let raw = fs::read(&path)?;
    let marker = serde_json::from_slice::<PendingUpdateMarker>(&raw)
        .map_err(|e| ReleaseError::Other(format!("更新标记损坏: {e}")))?;
    Ok(Some(marker))
}

pub fn prepare_update_snapshot(
    root: &Path,
    db: &MemoryDb,
    from_version: &str,
    to_version: &str,
    now_ms: i64,
) -> Result<PendingUpdateMarker, ReleaseError> {
    let backups = root.join("backups");
    fs::create_dir_all(&backups)?;
    let stamp = crate::uid();
    let db_backup_name = format!("pre-update-{stamp}.db");
    let db_backup_path = backups.join(&db_backup_name);
    db.backup_database(&db_backup_path)
        .map_err(|e| ReleaseError::Other(format!("数据库备份失败: {e}")))?;

    let config_src = root.join("config/app.json");
    let config_backup_dir = if config_src.try_exists()? {
        let dir_name = format!("pre-update-{stamp}-config");
        let dir_path = backups.join(&dir_name);
        fs::create_dir_all(&dir_path)?;
        let dst = dir_path.join("app.json");
        let bytes = fs::read(&config_src)?;
        atomic_write_bytes(&dst, &bytes)?;
        let hash = sha256_file(&dst)?;
        atomic_write_bytes(&sidecar_path(&dst), format!("{hash}\n").as_bytes())?;
        Some(dir_name)
    } else {
        None
    };

    let marker = PendingUpdateMarker {
        from_version: from_version.to_owned(),
        to_version: to_version.to_owned(),
        db_backup: db_backup_name,
        config_backup_dir,
        failed_starts: 0,
        created_at_ms: now_ms,
    };
    let encoded = serde_json::to_vec_pretty(&marker)
        .map_err(|e| ReleaseError::Other(format!("更新标记序列化失败: {e}")))?;
    atomic_write_bytes(&marker_path(root), &encoded)?;
    Ok(marker)
}

pub fn record_startup_attempt(root: &Path) -> Result<Option<PendingUpdateStatus>, ReleaseError> {
    let Some(mut marker) = read_pending_marker(root)? else {
        return Ok(None);
    };
    marker.failed_starts = marker.failed_starts.saturating_add(1);
    let encoded = serde_json::to_vec_pretty(&marker)
        .map_err(|e| ReleaseError::Other(format!("更新标记序列化失败: {e}")))?;
    atomic_write_bytes(&marker_path(root), &encoded)?;
    Ok(Some(PendingUpdateStatus::from(&marker)))
}

/// Drop only the matching handoff marker. A failed installer did not launch
/// the new version, and must never count as a successful startup.
pub(crate) fn cancel_unstarted_update(
    root: &Path,
    expected: &PendingUpdateStatus,
) -> Result<(), ReleaseError> {
    let marker = read_pending_marker(root)?.ok_or(ReleaseError::NoPendingUpdate)?;
    if marker.failed_starts != 0 || &PendingUpdateStatus::from(&marker) != expected {
        return Err(ReleaseError::Other("更新状态已变化，已保留恢复标记".into()));
    }
    fs::remove_file(marker_path(root))?;
    Ok(())
}

pub fn confirm_startup_healthy(root: &Path, force_clear: bool) -> Result<bool, ReleaseError> {
    let Some(marker) = read_pending_marker(root)? else {
        return Ok(false);
    };
    if marker.failed_starts < 2 || force_clear {
        fs::remove_file(marker_path(root))?;
        return Ok(true);
    }
    Ok(false)
}

pub fn rollback_pending_update(
    root: &Path,
    db: &MemoryDb,
) -> Result<PendingUpdateMarker, ReleaseError> {
    let marker = read_pending_marker(root)?.ok_or(ReleaseError::NoPendingUpdate)?;
    if !valid_single_segment(&marker.db_backup) {
        return Err(ReleaseError::IntegrityFailed("数据库备份路径非法".into()));
    }
    let backups = root.join("backups");
    let db_src = backups.join(&marker.db_backup);
    verify_file_checksum(&db_src)?;

    let config_bytes = match &marker.config_backup_dir {
        Some(dir_name) => {
            if !valid_single_segment(dir_name) {
                return Err(ReleaseError::IntegrityFailed("配置备份路径非法".into()));
            }
            let cfg_src = backups.join(dir_name).join("app.json");
            verify_file_checksum(&cfg_src)?;
            Some(fs::read(&cfg_src)?)
        }
        None => None,
    };

    db.close_for_wipe()
        .map_err(|e| ReleaseError::Other(format!("关闭数据库失败: {e}")))?;
    pet_memory::restore_database(&db_src, root.join("data/memory.db"))
        .map_err(|e| ReleaseError::IntegrityFailed(format!("数据库回滚失败: {e}")))?;
    if let Some(bytes) = config_bytes {
        atomic_write_bytes(&root.join("config/app.json"), &bytes)?;
    }
    let path = marker_path(root);
    if path.try_exists()? {
        fs::remove_file(path)?;
    }
    Ok(marker)
}

/// Convert Unix epoch days to (year, month, day) in the proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (y + i64::from(m <= 2), m, d)
}

fn utc_date_stamp(now_ms: i64) -> String {
    let days = now_ms.div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn prune_files(dir: &Path, prefix: &str, suffix: &str, max_keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut matched = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(prefix) && name.ends_with(suffix) && path.is_file() {
            matched.push((name.to_owned(), path));
        }
    }
    matched.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in matched.into_iter().skip(max_keep) {
        let _ = fs::remove_file(path);
    }
}

fn prune_old_app_logs(logs_dir: &Path, now_ms: i64) {
    let cutoff_secs = now_ms.saturating_sub(MAX_APP_LOG_DAYS_MS).max(0) as u64 / 1000;
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("app-") || !name.ends_with(".log") || !path.is_file() {
            continue;
        }
        let modified_secs = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(cutoff_secs);
        if modified_secs < cutoff_secs {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn append_redacted_log(root: &Path, now_ms: i64, level: &str, message: &str) -> io::Result<()> {
    let logs = root.join("logs");
    fs::create_dir_all(&logs)?;
    let path = logs.join(format!("app-{}.log", utc_date_stamp(now_ms)));
    let clean = Redactor::diagnostic().redact(message);
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "[{now_ms}] [{level}] {clean}")?;
    prune_old_app_logs(&logs, now_ms);
    Ok(())
}

pub fn record_crash_log(
    root: &Path,
    now_ms: i64,
    summary: &str,
    location: Option<&str>,
    backtrace: Option<&str>,
) -> io::Result<PathBuf> {
    let logs = root.join("logs");
    fs::create_dir_all(&logs)?;
    let redactor = Redactor::diagnostic();
    let mut path = logs.join(format!("crash-{now_ms}.log"));
    if path.exists() {
        path = logs.join(format!("crash-{now_ms}-{}.log", crate::uid()));
    }
    let mut body = format!(
        "timestamp_ms={now_ms}\nsummary={}\n",
        redactor.redact(summary)
    );
    if let Some(loc) = location {
        body.push_str(&format!("location={}\n", redactor.redact(loc)));
    }
    if let Some(bt) = backtrace {
        body.push_str("backtrace:\n");
        body.push_str(&redactor.redact(bt));
        body.push('\n');
    }
    fs::write(&path, body)?;
    prune_files(&logs, "crash-", ".log", MAX_CRASH_LOGS);
    Ok(path)
}

/// Best-effort panic-time volume restore using a short read-only SQLite lookup and sync Win32 COM.
pub fn emergency_volume_restore_from_db(db_path: &Path) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let Some(raw) =
        pet_memory::latest_pending_volume_snapshot(db_path, now_ms, MAX_VOLUME_SNAPSHOT_AGE_MS)
    else {
        return;
    };
    let Ok(snapshot) = serde_json::from_value::<VolumeSnapshot>(raw) else {
        return;
    };
    if (0.0..=1.0).contains(&snapshot.master_scalar) {
        let _ = pet_platform::emergency_restore_volume_sync(snapshot.master_scalar, snapshot.muted);
    }
}

fn collect_redacted_files(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    max_files: usize,
    min_mtime_secs: Option<u64>,
    max_total_bytes: usize,
) -> Result<Vec<(String, String)>, ReleaseError> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.starts_with(prefix) || !name.ends_with(suffix) || !path.is_file() {
            continue;
        }
        if let Some(min_secs) = min_mtime_secs {
            let mtime = entry
                .metadata()?
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if mtime < min_secs {
                continue;
            }
        }
        items.push((name, path));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    let redactor = Redactor::diagnostic();
    let mut used = 0usize;
    let mut out = Vec::new();
    for (name, path) in items.into_iter().take(max_files) {
        if used >= max_total_bytes {
            break;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let remaining = max_total_bytes - used;
        let truncated = if raw.len() > remaining {
            let mut end = remaining;
            while !raw.is_char_boundary(end) {
                end -= 1;
            }
            &raw[..end]
        } else {
            &raw
        };
        let clean = redactor.redact(truncated);
        validate_diagnostic_text_clean(&clean).map_err(|e| {
            ReleaseError::IntegrityFailed(format!("诊断日志脱敏校验失败 ({name}): {e}"))
        })?;
        used += clean.len();
        out.push((name, clean));
    }
    Ok(out)
}

pub fn build_diagnostic_zip(
    root: &Path,
    summary_json: &Value,
    now_ms: i64,
) -> Result<(String, Vec<u8>), ReleaseError> {
    let summary_text = serde_json::to_string_pretty(summary_json)
        .map_err(|e| ReleaseError::Other(format!("诊断摘要序列化失败: {e}")))?;
    validate_diagnostic_bundle_clean(&summary_text)
        .map_err(|e| ReleaseError::IntegrityFailed(format!("诊断摘要包含敏感信息: {e}")))?;

    let logs_dir = root.join("logs");
    let min_secs = now_ms.saturating_sub(MAX_APP_LOG_DAYS_MS).max(0) as u64 / 1000;
    let app_logs = collect_redacted_files(
        &logs_dir,
        "app-",
        ".log",
        14,
        Some(min_secs),
        MAX_SECTION_BYTES,
    )?;
    let crash_logs = collect_redacted_files(
        &logs_dir,
        "crash-",
        ".log",
        MAX_DIAG_CRASH_LOGS,
        None,
        MAX_SECTION_BYTES,
    )?;

    let mut buffer = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buffer);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer
            .start_file("summary.json", options)
            .map_err(|e| ReleaseError::Other(e.to_string()))?;
        writer.write_all(summary_text.as_bytes())?;
        for (name, body) in app_logs {
            writer
                .start_file(format!("logs/{name}"), options)
                .map_err(|e| ReleaseError::Other(e.to_string()))?;
            writer.write_all(body.as_bytes())?;
        }
        for (name, body) in crash_logs {
            writer
                .start_file(format!("crashes/{name}"), options)
                .map_err(|e| ReleaseError::Other(e.to_string()))?;
            writer.write_all(body.as_bytes())?;
        }
        writer
            .finish()
            .map_err(|e| ReleaseError::Other(e.to_string()))?;
    }

    let bytes = buffer.into_inner();
    let filename = format!("diagnostics-{now_ms}.zip");
    let diag_dir = root.join("diagnostics");
    fs::create_dir_all(&diag_dir)?;
    atomic_write_bytes(&diag_dir.join(&filename), &bytes)?;
    prune_files(&diag_dir, "diagnostics-", ".zip", MAX_DIAG_ZIPS);
    Ok((filename, bytes))
}
