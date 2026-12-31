//! [V1-Must] Provenance, private/shared recall and user-controlled lifecycle.
use crate::{changed, sha256, MemoryDb, MemoryError, Result, TextRedactor};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use uuid::Uuid;

const DAY: i64 = 86_400_000;

// Writer-only scalar function keeps the sweep set-based without depending
// on the host SQLite build's optional math extensions.
pub(crate) fn register_decay(c: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags as Flags;
    c.create_scalar_function(
        "memory_decay",
        4,
        Flags::SQLITE_UTF8 | Flags::SQLITE_DETERMINISTIC | Flags::SQLITE_DIRECTONLY,
        |ctx| {
            let now = ctx.get::<i64>(0)?;
            let last = ctx.get::<i64>(1)?;
            let count = ctx.get::<f64>(2)?;
            let importance = ctx.get::<f64>(3)?;
            let days = now.saturating_sub(last).max(0) as f64 / DAY as f64;
            // A never-read, minimally important note crosses 0.15 at 90 days.
            Ok(((-0.0211 * days).exp() + 0.20 * importance + 0.02 * count.ln_1p()).clamp(0., 1.))
        },
    )?;
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub enum Visibility {
    NormalOnly,
    IncludeLocalOnly,
}

macro_rules! kind {
    ($name:ident { $($variant:ident => $key:literal),+ }) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        pub enum $name { $(#[serde(rename=$key)] $variant),+ }
        impl rusqlite::ToSql for $name {
            fn to_sql(&self,a:rusqlite::types::Assign<'_>)->rusqlite::Result<()> {
                match self { $(Self::$variant=>$key),+ }.to_sql(a)
            }
        }
        impl rusqlite::types::FromSql for $name {
            fn column_result(value:rusqlite::types::ValueRef<'_>)->rusqlite::types::FromSqlResult<Self> {
                match value.as_str()? { $($key=>Ok(Self::$variant),)+ _=>Err(rusqlite::types::FromSqlError::InvalidType) }
            }
        }
    }
}

kind!(Source { UserCorrection=>"user_correction", UserExplicit=>"user_explicit", TaskAudit=>"task_audit",
    PresenceInferred=>"presence_inferred", ChatExtract=>"chat_extract", ManualImport=>"manual_import" });
kind!(Category { Preference=>"preference", Fact=>"fact", Habit=>"habit", HealthEvent=>"health_event",
    TaskLesson=>"task_lesson", Impression=>"impression", Grudge=>"grudge", BondMilestone=>"bond_milestone" });
kind!(Sensitivity { Normal=>"normal", LocalOnly=>"local_only", Restricted=>"restricted" });
kind!(Status { Active=>"active", Archived=>"archived", Deleted=>"deleted_tombstone" });
kind!(Conflict { None=>"none", Superseded=>"superseded", Unresolved=>"unresolved", ResolvedByUser=>"resolved_by_user" });

impl Source {
    fn confidence(self) -> f64 {
        match self {
            Self::UserCorrection => 1.0,
            Self::UserExplicit => 0.95,
            Self::TaskAudit => 0.90,
            Self::PresenceInferred => 0.85,
            Self::ChatExtract => 0.65,
            Self::ManualImport => 0.70,
        }
    }
}

/// Portable format. No internal IDs, authority, or conflict state are trusted on import.
/// None means shared_user and Some(pet_id) means pet_private.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryInput {
    pub pet_id: Option<String>,
    pub category: Category,
    pub subject_key: Option<String>,
    pub content: String,
    pub sensitivity: Sensitivity,
    pub importance: f64,
    pub expires_at_ms: Option<i64>,
    pub pinned: bool,
}

impl MemoryInput {
    pub fn new(category: Category, content: impl Into<String>) -> Self {
        Self {
            pet_id: None,
            category,
            subject_key: None,
            content: content.into(),
            sensitivity: Sensitivity::Normal,
            importance: 0.5,
            expires_at_ms: None,
            pinned: false,
        }
    }

    fn sanitize(&mut self, r: &dyn TextRedactor) -> Result<()> {
        if self.content.trim().is_empty()
            || self.content.contains('\0')
            || !(0.0..=1.0).contains(&self.importance)
            || self
                .pet_id
                .as_ref()
                .is_some_and(|p| p.trim().is_empty() || r.redact(p) != *p)
        {
            return Err(MemoryError::Invalid("memory content, importance or pet_id"));
        }
        self.content = r.redact(self.content.trim());
        self.subject_key = self
            .subject_key
            .as_ref()
            .map(|s| r.redact(s.trim()).to_lowercase())
            .filter(|s| !s.is_empty());
        static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            "(?i)私密|健康备注|病历|诊断|用药|处方|病史|血压|血糖|经期|抑郁|medical history|diagnosis|prescription|blood pressure").unwrap()
        });
        if self.sensitivity == Sensitivity::Normal
            && (PRIVATE.is_match(&self.content)
                || self
                    .subject_key
                    .as_deref()
                    .is_some_and(|s| PRIVATE.is_match(s)))
        {
            self.sensitivity = Sensitivity::LocalOnly;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Memory {
    pub id: String,
    pub data: MemoryInput,
    pub source_type: Source,
    pub source_ref: Option<String>,
    pub confidence: f64,
    pub decay_score: f64,
    pub access_count: i64,
    pub last_accessed_ms: Option<i64>,
    pub user_corrected: bool,
    pub dedup_hash: String,
    pub merged_into_id: Option<String>,
    pub supersedes_id: Option<String>,
    pub conflict_status: Conflict,
    pub status: Status,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

fn record(r: &Row<'_>) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: r.get("id")?,
        data: MemoryInput {
            pet_id: r.get("pet_id")?,
            category: r.get("category")?,
            subject_key: r.get("subject_key")?,
            content: r.get("content")?,
            sensitivity: r.get("sensitivity_level")?,
            importance: r.get("importance")?,
            expires_at_ms: r.get("expires_at_ms")?,
            pinned: r.get("pinned")?,
        },
        source_type: r.get("source_type")?,
        source_ref: r.get("source_ref")?,
        confidence: r.get("confidence")?,
        decay_score: r.get("decay_score")?,
        access_count: r.get("access_count")?,
        last_accessed_ms: r.get("last_accessed_ms")?,
        user_corrected: r.get("user_corrected")?,
        dedup_hash: r.get("dedup_hash")?,
        merged_into_id: r.get("merged_into_id")?,
        supersedes_id: r.get("supersedes_id")?,
        conflict_status: r.get("conflict_status")?,
        status: r.get("status")?,
        created_at_ms: r.get("created_at_ms")?,
        updated_at_ms: r.get("updated_at_ms")?,
    })
}

fn hash(content: &str) -> String {
    static PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\p{P}]+").unwrap());
    let normalized = PUNCT.replace_all(content, "").to_lowercase();
    sha256(if normalized.is_empty() {
        content
    } else {
        &normalized
    })[..32]
        .into()
}

fn get(c: &Connection, id: &str) -> Result<Memory> {
    Ok(c.query_row("SELECT * FROM memories WHERE id=?1", [id], record)?)
}

fn active(c: &Connection, id: &str) -> Result<Memory> {
    let m = get(c, id)?;
    if m.status != Status::Active {
        return Err(MemoryError::InvalidState);
    }
    Ok(m)
}

fn supersede(c: &Connection, id: &str, now: i64) -> Result<()> {
    changed(c.execute(
        "UPDATE memories SET status='archived',conflict_status='superseded',updated_at_ms=?2
        WHERE id=?1 AND status='active'",
        params![id, now],
    )?)
}

struct Provenance<'a> {
    source: Source,
    reference: Option<&'a str>,
    confidence: f64,
    replaces: Option<&'a str>,
}

fn insert(c: &Connection, data: &MemoryInput, p: Provenance<'_>, now: i64) -> Result<String> {
    let digest = hash(&data.content);
    let scope = if data.pet_id.is_some() {
        "pet_private"
    } else {
        "shared_user"
    };
    // Never turn a private hit into a visible access-count/conflict oracle.
    let duplicate = c
        .query_row(
            "SELECT id FROM memories WHERE status='active' AND dedup_hash=?1
        AND scope=?2 AND pet_id IS ?3 AND sensitivity_level=?4",
            params![digest, scope, data.pet_id, data.sensitivity],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let correction = p.source == Source::UserCorrection;
    if let Some(id) = &duplicate {
        c.execute("UPDATE memories SET access_count=access_count+1, last_accessed_ms=?2,updated_at_ms=?2,
            confidence=CASE WHEN source_type='presence_inferred' AND NOT ?4 THEN min(0.85,max(confidence,?3)) ELSE max(confidence,?3) END,
            source_type=CASE WHEN ?4 THEN 'user_correction' ELSE source_type END,
            user_corrected=max(user_corrected,?4),supersedes_id=coalesce(?5,supersedes_id)
            WHERE id=?1",params![id,now,p.confidence,correction,p.replaces])?;
        if !correction {
            return Ok(id.clone());
        }
    }

    let mut replaces = p.replaces.map(str::to_owned);
    let mut conflict = Conflict::None;
    if let Some(subject) = &data.subject_key {
        let mut stmt=c.prepare("SELECT id,source_type FROM memories WHERE status='active'
            AND scope=?1 AND pet_id IS ?2 AND sensitivity_level=?3 AND subject_key=?4 AND dedup_hash<>?5
            ORDER BY updated_at_ms DESC,id DESC")?;
        let entries = stmt
            .query_map(
                params![scope, data.pet_id, data.sensitivity, subject, digest],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Source>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, source) in entries {
            if correction || p.source.confidence() > source.confidence() {
                supersede(c, &id, now)?;
                replaces.get_or_insert(id);
            } else {
                conflict = Conflict::Unresolved;
                c.execute(
                    "UPDATE memories SET conflict_status='unresolved',updated_at_ms=?2 WHERE id=?1",
                    params![id, now],
                )?;
            }
        }
    }
    if let Some(id) = duplicate {
        c.execute("UPDATE memories SET conflict_status=?2,supersedes_id=coalesce(?3,supersedes_id) WHERE id=?1",
            params![id,conflict,replaces])?;
        return Ok(id);
    }
    let id = Uuid::now_v7().to_string();
    c.execute(
        "INSERT INTO memories(id,scope,pet_id,category,subject_key,content,source_type,source_ref,
        sensitivity_level,confidence,importance,pinned,user_corrected,dedup_hash,supersedes_id,
        conflict_status,expires_at_ms,created_at_ms,updated_at_ms)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?18)",
        params![
            id,
            scope,
            data.pet_id,
            data.category,
            data.subject_key,
            data.content,
            p.source,
            p.reference,
            data.sensitivity,
            p.confidence,
            data.importance,
            data.pinned,
            correction,
            digest,
            replaces,
            conflict,
            data.expires_at_ms,
            now
        ],
    )?;
    Ok(id)
}

#[derive(Debug, Clone, Copy)]
pub enum PortableFormat {
    Json,
    JsonLines,
}

impl MemoryDb {
    pub fn remember(
        &self,
        mut data: MemoryInput,
        source: Source,
        reference: Option<&str>,
        now: i64,
    ) -> Result<String> {
        data.sanitize(&*self.redactor)?;
        let reference = reference.map(|s| self.redactor.redact(s));
        let p = Provenance {
            source,
            reference: reference.as_deref(),
            confidence: source.confidence(),
            replaces: None,
        };
        self.store(&data, p, now)
    }

    pub fn remember_presence(
        &self,
        mut data: MemoryInput,
        session: &str,
        confidence: f64,
        now: i64,
    ) -> Result<String> {
        if !(0.0..=1.0).contains(&confidence) {
            return Err(MemoryError::Invalid("presence confidence"));
        }
        data.sanitize(&*self.redactor)?;
        self.store(
            &data,
            Provenance {
                source: Source::PresenceInferred,
                reference: Some(&self.redactor.redact(session)),
                confidence: confidence.min(0.85),
                replaces: None,
            },
            now,
        )
    }

    fn store(&self, data: &MemoryInput, p: Provenance<'_>, now: i64) -> Result<String> {
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let id = insert(&tx, data, p, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// Dashboard only. Includes archived, restricted and soft-deleted records.
    pub fn memory(&self, id: &str) -> Result<Memory> {
        get(&*self.read()?, id)
    }

    pub fn correct_memory(&self, id: &str, content: &str, now: i64) -> Result<String> {
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let mut data = active(&tx, id)?.data;
        data.content = content.to_owned();
        data.sanitize(&*self.redactor)?;
        supersede(&tx, id, now)?;
        let new = insert(
            &tx,
            &data,
            Provenance {
                source: Source::UserCorrection,
                reference: Some(id),
                confidence: 1.0,
                replaces: Some(id),
            },
            now,
        )?;
        tx.commit()?;
        Ok(new)
    }

    pub fn resolve_conflict(&self, winner: &str, now: i64) -> Result<()> {
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let m = active(&tx, winner)?;
        if m.conflict_status != Conflict::Unresolved {
            return Err(MemoryError::InvalidState);
        }
        tx.execute("UPDATE memories SET status='archived',conflict_status='superseded',updated_at_ms=?2
            WHERE id<>?1 AND status='active' AND subject_key=?3 AND pet_id IS ?4 AND sensitivity_level=?5
            AND conflict_status='unresolved'",params![winner,now,m.data.subject_key,m.data.pet_id,m.data.sensitivity])?;
        tx.execute(
            "UPDATE memories SET conflict_status='resolved_by_user',updated_at_ms=?2 WHERE id=?1",
            params![winner, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn merge_memories(&self, from: &str, into: &str, now: i64) -> Result<()> {
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let source = active(&tx, from)?;
        let target = active(&tx, into)?;
        if from == into
            || source.data.pet_id != target.data.pet_id
            || source.data.sensitivity != target.data.sensitivity
        {
            return Err(MemoryError::InvalidState);
        }
        tx.execute(
            "UPDATE memories SET status='archived',merged_into_id=?2,updated_at_ms=?3 WHERE id=?1",
            params![from, into, now],
        )?;
        tx.execute(
            "UPDATE memories SET access_count=access_count+?2,importance=max(importance,?3),
            pinned=max(pinned,?4),updated_at_ms=?5 WHERE id=?1",
            params![
                into,
                source.access_count,
                source.data.importance,
                source.data.pinned,
                now
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Record actual use separately, so read-only search never mutates the database.
    pub fn record_memory_access(&self, id: &str, now: i64) -> Result<()> {
        changed(self.write()?.execute(
            "UPDATE memories SET access_count=access_count+1,
            last_accessed_ms=?2, updated_at_ms=?2 WHERE id=?1 AND status='active'",
            params![id, now],
        )?)
    }

    pub fn set_pinned(&self, id: &str, pinned: bool, now: i64) -> Result<()> {
        changed(self.write()?.execute(
            "UPDATE memories SET pinned=?2,updated_at_ms=?3 WHERE id=?1
            AND status<>'deleted_tombstone'",
            params![id, pinned, now],
        )?)
    }

    pub fn set_archived(&self, id: &str, archived: bool, now: i64) -> Result<()> {
        changed(self.write()?.execute(
            "UPDATE memories SET status=?2,updated_at_ms=?3 WHERE id=?1
            AND status<>'deleted_tombstone' AND merged_into_id IS NULL AND
            (?2='archived' OR NOT EXISTS(SELECT 1 FROM memories m WHERE m.status='active'
            AND m.dedup_hash=memories.dedup_hash AND m.pet_id IS memories.pet_id
            AND m.sensitivity_level=memories.sensitivity_level))",
            params![
                id,
                if archived {
                    Status::Archived
                } else {
                    Status::Active
                },
                now
            ],
        )?)
    }

    pub fn delete_memory(&self, id: &str, now: i64) -> Result<()> {
        changed(self.write()?.execute(
            "UPDATE memories SET status='deleted_tombstone',updated_at_ms=?2
            WHERE id=?1 AND status<>'deleted_tombstone'",
            params![id, now],
        )?)
    }

    /// No filters means clear all, including archived records.
    pub fn delete_memories(
        &self,
        category: Option<Category>,
        pet: Option<&str>,
        now: i64,
    ) -> Result<usize> {
        Ok(self.write()?.execute("UPDATE memories SET status='deleted_tombstone',updated_at_ms=?3
            WHERE status<>'deleted_tombstone' AND (?1 IS NULL OR category=?1) AND (?2 IS NULL OR pet_id=?2)",
            params![category,pet,now])?)
    }

    pub fn purge_memory(&self, id: &str) -> Result<()> {
        let writer = self.write()?;
        changed(writer.execute("DELETE FROM memories WHERE id=?1", [id])?)?;
        // Compact FTS delete markers before rebuilding the database file.
        writer.execute(
            "INSERT INTO memories_fts(memories_fts) VALUES(?1)",
            ["optimize"],
        )?;
        writer.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Returns number archived. Recompute from the original weight so repeated
    /// sweeps on the same day don't compound decay.
    pub fn run_lifecycle_sweep(&self, now: i64) -> Result<usize> {
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        tx.execute(
            "DELETE FROM memories WHERE status='deleted_tombstone' AND updated_at_ms<=?1",
            [now.saturating_sub(7 * DAY)],
        )?;
        tx.execute("UPDATE memories SET decay_score=memory_decay(?1,coalesce(last_accessed_ms,created_at_ms),access_count,importance)
            WHERE status='active' AND pinned=0 AND user_corrected=0",[now])?;
        let archived = tx.execute(
            "UPDATE memories SET status='archived',updated_at_ms=?1
            WHERE status='active' AND pinned=0 AND user_corrected=0
              AND (expires_at_ms<=?1 OR decay_score<0.15)",
            [now],
        )?;
        tx.commit()?;
        Ok(archived)
    }

    /// Shared memories plus those of the selected pet. Use None for shared only.
    /// Dashboard only. Includes restricted memories, unlike agent retrieval.
    pub fn dashboard_memories(&self, conflicts: bool) -> Result<Vec<Memory>> {
        let conn = self.read()?;
        let mut stmt=conn.prepare("SELECT * FROM memories WHERE status!='deleted_tombstone' AND (NOT ?1 OR conflict_status='unresolved') ORDER BY updated_at_ms DESC LIMIT 200")?;
        let rows = stmt
            .query_map([conflicts], record)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn memory_search(
        &self,
        query: &str,
        visibility: Visibility,
        pet: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Memory>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(vec![]);
        }
        let (sql, pattern) = if query.chars().count() < 3 {
            ("SELECT m.* FROM memories m WHERE (m.content LIKE ?1 ESCAPE '!' OR m.subject_key LIKE ?1 ESCAPE '!')
             AND m.status='active' AND (m.scope='shared_user' OR m.pet_id=?2)
             AND (m.sensitivity_level='normal' OR (?3 AND m.sensitivity_level='local_only'))
             ORDER BY m.pinned DESC,m.updated_at_ms DESC LIMIT ?4",
             format!("%{}%",query.replace('!',"!!").replace('%',"!%").replace('_',"!_")))
        } else {
            ("SELECT m.* FROM memories_fts JOIN memories m ON m.rowid=memories_fts.rowid
             WHERE memories_fts MATCH ?1 AND m.status='active' AND (m.scope='shared_user' OR m.pet_id=?2)
             AND (m.sensitivity_level='normal' OR (?3 AND m.sensitivity_level='local_only'))
             ORDER BY m.pinned DESC,m.updated_at_ms DESC LIMIT ?4",
             format!("\"{}\"",query.replace('"',"\"\"")))
        };
        let c = self.read()?;
        let mut stmt = c.prepare(sql)?;
        let hits = stmt.query_map(
            params![
                pattern,
                pet,
                matches!(visibility, Visibility::IncludeLocalOnly),
                limit.min(200) as i64
            ],
            record,
        )?;
        Ok(hits.collect::<rusqlite::Result<_>>()?)
    }

    pub fn export_memories(
        &self,
        format: PortableFormat,
        visibility: Visibility,
    ) -> Result<String> {
        let c = self.read()?;
        let mut stmt=c.prepare("SELECT * FROM memories WHERE status='active'
            AND (sensitivity_level='normal' OR (?1 AND sensitivity_level='local_only')) ORDER BY id")?;
        let mut items = vec![];
        for row in stmt.query_map([matches!(visibility, Visibility::IncludeLocalOnly)], record)? {
            let mut data = row?.data;
            data.sanitize(&*self.redactor)?;
            items.push(data);
        }
        let text = match format {
            PortableFormat::Json => serde_json::to_string(&items)?,
            PortableFormat::JsonLines => items
                .iter()
                .map(serde_json::to_string)
                .collect::<serde_json::Result<Vec<_>>>()?
                .join("\n"),
        };
        pet_security::validate_export_bundle_clean(&text).map_err(MemoryError::Invalid)?;
        Ok(text)
    }

    pub fn import_memories(
        &self,
        text: &str,
        format: PortableFormat,
        now: i64,
    ) -> Result<Vec<String>> {
        let items: Vec<MemoryInput> = match format {
            PortableFormat::Json => serde_json::from_str(text)?,
            PortableFormat::JsonLines => text
                .lines()
                .map(serde_json::from_str)
                .collect::<serde_json::Result<_>>()?,
        };
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let mut ids = vec![];
        for mut data in items {
            data.sanitize(&*self.redactor)?;
            ids.push(insert(
                &tx,
                &data,
                Provenance {
                    source: Source::ManualImport,
                    confidence: Source::ManualImport.confidence(),
                    reference: None,
                    replaces: None,
                },
                now,
            )?);
        }
        tx.commit()?;
        Ok(ids)
    }
}
