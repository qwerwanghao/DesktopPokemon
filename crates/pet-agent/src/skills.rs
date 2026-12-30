use pet_memory as db;
use pet_skills::*;
use serde_json::json;
use std::sync::Arc;

pub struct MemorySkillRegistryStore(pub Arc<db::MemoryDb>);
impl MemorySkillRegistryStore {
    fn decode(r: db::SkillRecord) -> Result<SkillRecord> {
        let meta = r.declared_perms_json;
        let index: SkillIndex =
            serde_json::from_value(meta["index"].clone()).map_err(|_| Error::Store)?;
        if index.id != r.skill_id {
            return Err(Error::Store);
        }
        Ok(SkillRecord {
            index,
            source: match r.source {
                db::SkillSource::Builtin => SkillSource::Builtin,
                db::SkillSource::UserLocal => SkillSource::UserLocal,
            },
            path: r.path.0.into(),
            version: r.version,
            content_sha256: r.content_sha256,
            enabled: r.enabled,
            trust_level: match r.trust_level {
                db::SkillTrust::Untrusted => SkillTrustLevel::Untrusted,
                db::SkillTrust::Reviewed => SkillTrustLevel::Reviewed,
                db::SkillTrust::Trusted => SkillTrustLevel::Trusted,
            },
            requested_permissions: serde_json::from_value(meta["permissions"].clone())
                .map_err(|_| Error::Store)?,
            required_tools: serde_json::from_value(meta["tools"].clone())
                .map_err(|_| Error::Store)?,
            references: serde_json::from_value(meta["references"].clone())
                .map_err(|_| Error::Store)?,
        })
    }
}
impl SkillRegistryStore for MemorySkillRegistryStore {
    fn get(&self, id: &str) -> Result<Option<SkillRecord>> {
        match self.0.skill_record(id) {
            Ok(r) => Self::decode(r).map(Some),
            Err(db::MemoryError::InvalidState) => Ok(None),
            Err(_) => Err(Error::Store),
        }
    }
    fn list(&self) -> Result<Vec<SkillRecord>> {
        self.0
            .list_skill_records()
            .map_err(|_| Error::Store)?
            .into_iter()
            .map(Self::decode)
            .collect()
    }
    fn save(&self, r: &SkillRecord) -> Result<()> {
        let now = crate::now();
        let previous = match self.0.skill_record(&r.index.id) {
            Ok(s) => s.reviewed_at_ms,
            Err(db::MemoryError::InvalidState) => None,
            Err(_) => return Err(Error::Store),
        };
        let source = match r.source {
            SkillSource::Builtin => db::SkillSource::Builtin,
            SkillSource::UserLocal => db::SkillSource::UserLocal,
        };
        let trust_level = match r.trust_level {
            SkillTrustLevel::Untrusted => db::SkillTrust::Untrusted,
            SkillTrustLevel::Reviewed => db::SkillTrust::Reviewed,
            SkillTrustLevel::Trusted => db::SkillTrust::Trusted,
        };
        let reviewed_at_ms = (r.trust_level != SkillTrustLevel::Untrusted
            && r.source == SkillSource::UserLocal)
            .then_some(previous.unwrap_or(now));
        let record = db::SkillRecord {
            skill_id: r.index.id.clone(),
            source,
            path: db::LocalPath(r.path.to_str().ok_or(Error::Unsafe)?.into()),
            version: r.version.clone(),
            content_sha256: r.content_sha256.clone(),
            enabled: r.enabled,
            trust_level,
            declared_perms_json: json!({
                "index":r.index,"permissions":r.requested_permissions,
                "tools":r.required_tools,"references":r.references
            }),
            reviewed_at_ms,
            updated_at_ms: now,
        };
        self.0.save_skill_record(&record).map_err(|_| Error::Store)
    }
    fn audit(&self, e: SkillAudit) -> Result<()> {
        crate::audit(
            &self.0,
            e.category,
            db::Severity::Warn,
            "skill integrity check failed",
            json!({"skill_id":e.skill_id}),
        )
        .map_err(|_| Error::Store)
    }
}
