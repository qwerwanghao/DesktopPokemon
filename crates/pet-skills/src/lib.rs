pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME, pet_security::CRATE_NAME];

mod files;
use files::*;
use pet_core::{RiskLevel, RouteTier};
pub use pet_security::SkillTrustLevel;
use pet_security::{PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsafe skill path, size or encoding")]
    Unsafe,
    #[error("executable content is forbidden")]
    Executable,
    #[error("invalid skill manifest or data")]
    Invalid,
    #[error("skill unavailable or untrusted")]
    Blocked,
    #[error("skill content changed; review required")]
    Tampered,
    #[error("skill requires an unavailable tool")]
    MissingTool,
    #[error("registry unavailable")]
    Store,
    #[error("skill file unavailable")]
    Io(#[from] std::io::Error),
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub min_app_version: String,
    pub description: String,
    pub triggers: Vec<String>,
    pub required_tools: Vec<String>,
    pub requested_permissions: Vec<String>,
    pub max_risk_level: RiskLevel,
    pub preferred_route_tier: RouteTier,
    pub pet_compatibility: Vec<String>,
}

fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn permission(s: &str) -> Option<RiskLevel> {
    let risk = match s.split_once(':') {
        Some((risk, scope)) if scope.split('.').all(safe_id) => risk,
        Some(_) => return None,
        None => s,
    };
    serde_json::from_value(serde_json::Value::from(risk)).ok()
}

impl Manifest {
    pub fn requests(&self, risk: RiskLevel) -> bool {
        self.requested_permissions
            .iter()
            .any(|p| permission(p) == Some(risk))
    }
}

pub fn parse(text: &str) -> Result<(Manifest, String)> {
    validate_text(MAIN, text)?;
    let text = text.replace("\r\n", "\n");
    let (yaml, body) = text
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .ok_or(Error::Invalid)?;
    let m: Manifest = serde_yaml_ng::from_str(yaml).map_err(|_| Error::Invalid)?;
    let valid = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
    if !safe_id(&m.id)
        || !valid(&m.name)
        || !valid(&m.description)
        || body.trim().is_empty()
        || semver::Version::parse(&m.version).is_err()
        || semver::Version::parse(&m.min_app_version).is_err()
        || m.triggers.iter().any(|s| !valid(s))
        || m.pet_compatibility.is_empty()
        || m.pet_compatibility.iter().any(|s| s != "*" && !safe_id(s))
        || m.required_tools.iter().any(|s| !s.split('.').all(safe_id))
        || m.requested_permissions
            .iter()
            .any(|p| permission(p).is_none_or(|r| r as u8 > m.max_risk_level as u8))
    {
        return Err(Error::Invalid);
    }
    Ok((m, body.to_owned()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillIndex {
    pub id: String,
    pub name: String,
    pub description: String,
    pub triggers: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillSource {
    Builtin,
    UserLocal,
}
#[derive(Debug, Clone)]
pub struct SkillRecord {
    pub index: SkillIndex,
    pub source: SkillSource,
    pub path: PathBuf,
    pub version: String,
    pub content_sha256: String,
    pub enabled: bool,
    pub trust_level: SkillTrustLevel,
    pub requested_permissions: Vec<String>,
    pub required_tools: Vec<String>,
    pub references: BTreeMap<String, String>,
}
#[derive(Debug, Clone)]
pub struct SkillAudit {
    pub category: &'static str,
    pub severity: &'static str,
    pub skill_id: String,
}

pub trait SkillRegistryStore: Send + Sync {
    fn get(&self, id: &str) -> Result<Option<SkillRecord>>;
    fn list(&self) -> Result<Vec<SkillRecord>>;
    fn save(&self, record: &SkillRecord) -> Result<()>;
    fn audit(&self, event: SkillAudit) -> Result<()>;
}

#[derive(Default)]
pub struct InMemorySkillRegistryStore {
    records: Mutex<BTreeMap<String, SkillRecord>>,
    pub events: Mutex<Vec<SkillAudit>>,
}
impl SkillRegistryStore for InMemorySkillRegistryStore {
    fn get(&self, id: &str) -> Result<Option<SkillRecord>> {
        Ok(self
            .records
            .lock()
            .map_err(|_| Error::Store)?
            .get(id)
            .cloned())
    }
    fn list(&self) -> Result<Vec<SkillRecord>> {
        Ok(self
            .records
            .lock()
            .map_err(|_| Error::Store)?
            .values()
            .cloned()
            .collect())
    }
    fn save(&self, r: &SkillRecord) -> Result<()> {
        self.records
            .lock()
            .map_err(|_| Error::Store)?
            .insert(r.index.id.clone(), r.clone());
        Ok(())
    }
    fn audit(&self, event: SkillAudit) -> Result<()> {
        self.events.lock().map_err(|_| Error::Store)?.push(event);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Activation {
    pub manifest: Manifest,
    pub body: String,
    pub trust: SkillTrustLevel,
    pub sha256: String,
}
impl Activation {
    pub fn evaluate(
        &self,
        gateway: &PermissionGateway<'_>,
        req: PermissionRequest<'_>,
    ) -> PermissionDecision {
        gateway.evaluate(&PermissionRequest {
            source: PermissionSource::Skill,
            principal: &self.manifest.id,
            skill_trust: self.trust,
            ..req
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub markdown: String,
    pub references: BTreeMap<String, String>,
}

/// Validate before seeding, using the same link and reparse-point rules as discovery.
pub fn checked_skill_directory(path: &Path) -> Result<PathBuf> {
    checked(path, true)
}

pub struct SkillRegistry {
    store: Arc<dyn SkillRegistryStore>,
    builtin: PathBuf,
    embedded: Option<&'static [(&'static str, &'static str)]>,
    user: PathBuf,
    // Serialize review, digest updates and trust resets for this registry.
    lock: Mutex<()>,
}
impl SkillRegistry {
    pub fn new(
        builtin: impl Into<PathBuf>,
        user: impl Into<PathBuf>,
        store: Arc<dyn SkillRegistryStore>,
    ) -> Self {
        Self {
            store,
            builtin: builtin.into(),
            embedded: None,
            user: user.into(),
            lock: Mutex::new(()),
        }
    }
    /// Never implicitly trust additional files in the writable extraction directory.
    pub fn with_embedded_builtins(
        mut self,
        files: &'static [(&'static str, &'static str)],
    ) -> Self {
        self.embedded = Some(files);
        self
    }
    fn root(&self, s: SkillSource) -> &Path {
        match s {
            SkillSource::Builtin => &self.builtin,
            SkillSource::UserLocal => &self.user,
        }
    }
    fn record(&self, id: &str) -> Result<SkillRecord> {
        self.store.get(id)?.ok_or(Error::Blocked)
    }
    fn tamper(&self, r: &mut SkillRecord) -> Result<()> {
        r.enabled = false;
        r.trust_level = SkillTrustLevel::Untrusted;
        self.store.save(r)?;
        self.store.audit(SkillAudit {
            category: "skill",
            severity: "warn",
            skill_id: r.index.id.clone(),
        })
    }
    fn verify(&self, r: &mut SkillRecord) -> Result<String> {
        let check = || {
            let root = checked(self.root(r.source), true)?;
            if !safe_id(&r.index.id) || root.join(&r.index.id) != r.path {
                return Err(Error::Unsafe);
            }
            tree(&r.path)?;
            let text = read(&r.path, MAIN)?;
            if hash(text.as_bytes()) != r.content_sha256 {
                return Err(Error::Tampered);
            }
            for (rel, expected) in &r.references {
                if hash(read(&r.path, rel).map_err(|_| Error::Tampered)?.as_bytes()) != *expected {
                    return Err(Error::Tampered);
                }
            }
            Ok(text)
        };
        match check() {
            Ok(text) => Ok(text),
            Err(e) => {
                self.tamper(r)?;
                Err(e)
            }
        }
    }
    fn register(&self, id: &str, source: SkillSource) -> Result<()> {
        if !safe_id(id) {
            return Err(Error::Unsafe);
        }
        let path = checked(self.root(source), true)?.join(id);
        if let Some(mut r) = self.store.get(id)? {
            if r.source != source || r.path != path {
                return Err(Error::Blocked);
            }
            match self.verify(&mut r) {
                Ok(_) => return Ok(()),
                Err(Error::Tampered) => {} // Refresh metadata, never reinstate trust.
                Err(e) => return Err(e),
            }
        }
        tree(&path)?;
        let text = read(&path, MAIN)?;
        if source == SkillSource::Builtin
            && self
                .embedded
                .is_some_and(|files| !files.contains(&(id, text.as_str())))
        {
            return Err(Error::Tampered);
        }
        let (m, _) = parse(&text)?;
        if m.id != id {
            return Err(Error::Invalid);
        }
        let builtin = source == SkillSource::Builtin && self.store.get(id)?.is_none();
        self.store.save(&SkillRecord {
            index: SkillIndex {
                id: m.id,
                name: m.name,
                description: m.description,
                triggers: m.triggers,
            },
            source,
            path,
            version: m.version,
            content_sha256: hash(text.as_bytes()),
            enabled: builtin,
            trust_level: if builtin {
                SkillTrustLevel::Trusted
            } else {
                SkillTrustLevel::Untrusted
            },
            requested_permissions: m.requested_permissions,
            required_tools: m.required_tools,
            references: BTreeMap::new(),
        })
    }
    pub fn discover(&self) -> Result<()> {
        let _lock = self.lock.lock().map_err(|_| Error::Store)?;
        for source in [SkillSource::Builtin, SkillSource::UserLocal] {
            let root = self.root(source);
            if matches!(fs::symlink_metadata(root),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                continue;
            }
            if source == SkillSource::Builtin {
                if let Some(files) = self.embedded {
                    for &(id, _) in files {
                        self.register(id, source)?;
                    }
                    continue;
                }
            }
            for e in fs::read_dir(checked(root, true)?)? {
                self.register(e?.file_name().to_str().ok_or(Error::Unsafe)?, source)?;
            }
        }
        Ok(())
    }
    pub fn index(&self) -> Result<Vec<SkillIndex>> {
        Ok(self
            .store
            .list()?
            .into_iter()
            .filter(|r| r.enabled && r.trust_level != SkillTrustLevel::Untrusted)
            .map(|r| r.index)
            .collect())
    }
    pub fn activate(&self, id: &str, tools: &HashSet<String>) -> Result<Activation> {
        let _lock = self.lock.lock().map_err(|_| Error::Store)?;
        let mut r = self.record(id)?;
        if !r.enabled || r.trust_level == SkillTrustLevel::Untrusted {
            return Err(Error::Blocked);
        }
        let (manifest, body) = parse(&self.verify(&mut r)?)?;
        if manifest.id != id
            || semver::Version::parse(&manifest.min_app_version).map_err(|_| Error::Invalid)?
                > semver::Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| Error::Invalid)?
        {
            return Err(Error::Blocked);
        }
        if !manifest.required_tools.iter().all(|t| tools.contains(t)) {
            return Err(Error::MissingTool);
        }
        Ok(Activation {
            manifest,
            body,
            trust: r.trust_level,
            sha256: r.content_sha256,
        })
    }
    pub fn match_trigger(&self, text: &str, tools: &HashSet<String>) -> Result<Option<Activation>> {
        self.index()?
            .into_iter()
            .find(|i| i.triggers.iter().any(|t| text.contains(t)))
            .map(|i| self.activate(&i.id, tools))
            .transpose()
    }
    fn reference_text(&self, r: &mut SkillRecord, rel: &str) -> Result<String> {
        reference(rel)?;
        let text = read(&r.path, rel)?;
        let digest = hash(text.as_bytes());
        if r.references.get(rel).is_some_and(|v| v != &digest) {
            self.tamper(r)?;
            return Err(Error::Tampered);
        }
        r.references.insert(rel.into(), digest);
        self.store.save(r)?;
        Ok(text)
    }
    pub fn load_reference(&self, id: &str, rel: &str) -> Result<String> {
        let _lock = self.lock.lock().map_err(|_| Error::Store)?;
        let mut r = self.record(id)?;
        if !r.enabled || r.trust_level == SkillTrustLevel::Untrusted {
            return Err(Error::Blocked);
        }
        self.verify(&mut r)?;
        self.reference_text(&mut r, rel)
    }
    fn update(
        &self,
        id: &str,
        level: Option<SkillTrustLevel>,
        enabled: Option<bool>,
    ) -> Result<()> {
        let _lock = self.lock.lock().map_err(|_| Error::Store)?;
        let mut r = self.record(id)?;
        if enabled != Some(false) {
            self.verify(&mut r)?;
        }
        if let Some(level) = level {
            r.trust_level = level;
        }
        if let Some(enabled) = enabled {
            r.enabled = enabled;
        }
        if r.enabled && r.trust_level == SkillTrustLevel::Untrusted {
            return Err(Error::Blocked);
        }
        self.store.save(&r)
    }
    pub fn enable(&self, id: &str) -> Result<()> {
        self.update(id, None, Some(true))
    }
    pub fn disable(&self, id: &str) -> Result<()> {
        self.update(id, None, Some(false))
    }
    pub fn mark_reviewed(&self, id: &str) -> Result<()> {
        self.update(id, Some(SkillTrustLevel::Reviewed), None)
    }
    pub fn mark_trusted(&self, id: &str) -> Result<()> {
        self.update(id, Some(SkillTrustLevel::Trusted), None)
    }
    pub fn reset_trust(&self, id: &str) -> Result<()> {
        self.update(id, Some(SkillTrustLevel::Untrusted), Some(false))
    }
    pub fn export_skill(&self, id: &str) -> Result<Package> {
        let _lock = self.lock.lock().map_err(|_| Error::Store)?;
        let mut r = self.record(id)?;
        let markdown = self.verify(&mut r)?;
        let mut references = BTreeMap::new();
        for rel in tree(&r.path)? {
            references.insert(rel.clone(), self.reference_text(&mut r, &rel)?);
        }
        Ok(Package {
            markdown,
            references,
        })
    }
    pub fn import_skill(&self, pkg: &Package) -> Result<()> {
        use std::io::Write;
        let _lock = self.lock.lock().map_err(|_| Error::Store)?;
        let id = parse(&pkg.markdown)?.0.id;
        if self.store.get(&id)?.is_some() {
            return Err(Error::Blocked);
        }
        for (rel, text) in &pkg.references {
            reference(rel)?;
            validate_text(rel, text)?;
        }
        let path = checked(&self.user, true)?.join(&id);
        fs::create_dir(&path)?;
        checked(&path, true)?;
        fs::File::create_new(path.join(MAIN))?.write_all(pkg.markdown.as_bytes())?;
        for (rel, text) in &pkg.references {
            let p = path.join(rel);
            let parent = p.parent().ok_or(Error::Unsafe)?;
            if !parent.exists() {
                fs::create_dir(parent)?;
            }
            checked(parent, true)?;
            fs::File::create_new(p)?.write_all(text.as_bytes())?;
        }
        self.register(&id, SkillSource::UserLocal)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-skills");
    }
}
