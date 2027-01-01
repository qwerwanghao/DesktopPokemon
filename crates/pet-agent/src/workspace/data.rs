use super::*;
use pet_memory::{PortableFormat, SandboxCallerScope, Visibility};
use pet_skills::{Package, SkillRegistryStore};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillAction {
    Review,
    Trust,
    Reset,
    Enable,
    Disable,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretTarget {
    Provider(String),
    Server(String),
    Whisper,
}
/// Only the Dashboard is authorized to submit this tagged contract.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Admin {
    Settings,
    SaveProvider {
        provider: Box<Provider>,
    },
    DeleteProvider {
        id: String,
    },
    ProbeProvider {
        id: String,
    },
    SaveRoutes {
        routes: Routes,
    },
    Secret {
        target: SecretTarget,
        value: Option<String>,
    },
    ReadSoul {
        id: String,
    },
    SaveSoul {
        id: String,
        markdown: String,
    },
    RestoreSoul {
        id: String,
    },
    Memories {
        conflicts: bool,
    },
    MemorySearch {
        query: String,
        pet_id: Option<String>,
    },
    MemoryCorrect {
        id: String,
        content: String,
    },
    MemoryPin {
        id: String,
        pinned: bool,
    },
    MemoryDelete {
        id: String,
    },
    ResolveConflict {
        id: String,
    },
    MemorySqlQuery {
        sql: String,
    },
    Timeline {
        verification_class: Option<VerificationClass>,
    },
    Audit {
        category: Option<String>,
    },
    SavePolicy {
        policy: Policy,
    },
    Skills,
    Skill {
        id: String,
        action: SkillAction,
    },
    ImportSkill {
        package: Package,
    },
    ExportSkill {
        id: String,
    },
    SaveServer {
        server: Server,
    },
    ReviewServer {
        id: String,
        server_reviewed: bool,
        read_only: Vec<String>,
    },
    DeleteServer {
        id: String,
    },
    ProbeServer {
        id: String,
    },
    SaveRetention {
        days: [u16; 3],
    },
    Prune,
    ExportMemories,
    ImportMemories {
        bundle: String,
    },
    Backup,
    Backups,
    Diagnostics,
    SaveVoice {
        voice: VoiceSettings,
    },
    SaveUpdates {
        updates: UpdateSettings,
    },
    SetUpdateReminder {
        version: String,
        action: UpdateReminder,
    },
    SaveStage {
        stage: StagePatch,
    },
    SetAutostart {
        enabled: bool,
    },
    DismissRollback,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Maintenance {
    Restore {
        name: String,
    },
    RollbackUpdate,
    FactoryWipe {
        confirmation: String,
        delete_pets: bool,
        delete_skills: bool,
    },
}
fn builtin(id: &str) -> Result<&'static str> {
    match id {
        "pikachu" => Ok(soul::PIKACHU),
        "gengar" => Ok(soul::GENGAR),
        _ => Err("未知人格".into()),
    }
}
impl Workspace {
    fn soul_path(&self, id: &str) -> Result<PathBuf> {
        builtin(id)?;
        Ok(self.root.join("souls").join(id).join("soul.md"))
    }
    pub(super) fn seed(&self, id: &str) -> Result<()> {
        let path = self.soul_path(id)?;
        let text = builtin(id)?;
        if !path.try_exists()? {
            atomic(&path, text.as_bytes())?
        }
        self.souls
            .lock()
            .unwrap()
            .insert(id.into(), Arc::new(Soul::parse(text.as_bytes())?));
        self.soul(id, None)?;
        Ok(())
    }
    pub(super) fn soul(&self, id: &str, save: Option<String>) -> Result<Value> {
        let path = self.soul_path(id)?;
        let mut souls = self.souls.lock().unwrap();
        let editing = save.is_some();
        let text = match save {
            Some(s) => s,
            None => match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(_) => {
                    let live = &souls[id];
                    return Ok(
                        json!({"markdown":"","metadata":live.meta,"soul_sha256":live.soul_sha256,"valid":false,"error":"无法读取 UTF-8 人格文件，使用上次有效版本"}),
                    );
                }
            },
        };
        let parsed = Soul::parse(text.as_bytes()).and_then(|s| {
            if s.meta.pet_id == id {
                Ok(s)
            } else {
                Err(pet_memory::MemoryError::Invalid("pet_id"))
            }
        });
        let error = match parsed {
            Ok(s) => {
                if editing {
                    atomic(&path, text.as_bytes())?
                }
                let row = self.db.pet(id)?;
                if row.soul_sha256 != s.soul_sha256 || Path::new(&row.soul_path.0) != path {
                    self.db.update_soul(
                        id,
                        path.to_str().ok_or("无效路径")?,
                        &s.soul_sha256,
                        now(),
                    )?;
                }
                souls.insert(id.into(), Arc::new(s));
                None
            }
            Err(e) if editing => return Err(e.into()),
            Err(e) => Some(e.to_string()),
        };
        let live = &souls[id];
        Ok(
            json!({"markdown":text,"metadata":live.meta,"soul_sha256":live.soul_sha256,"valid":error.is_none(),"error":error}),
        )
    }
    async fn settings(&self, c: &Config) -> Result<Value> {
        let mut providers = vec![];
        for p in c.providers.values() {
            let provider = self.provider(p)?;
            providers.push(json!({"config":p,"descriptor":provider.descriptor(),"has_secret":self.secrets.get_secret(&p.id,"api_key")?.is_some(),"usage_totals":self.db.usage_totals(Some(&p.id),now())?}));
        }
        let mut servers = vec![];
        for s in c.servers.values() {
            let key = s
                .auth
                .as_ref()
                .map(|k| self.secrets.get_secret(&s.id, k))
                .transpose()?
                .flatten();
            servers.push(json!({"config":s,"has_secret":key.is_some()}));
        }
        let [emergency, spotlight] = *self.hotkeys.lock().unwrap();
        let autostart = self.platform.get_autostart().await.unwrap_or(false);
        let warning_detail = self.warning_detail.read().unwrap().clone();
        Ok(
            json!({"config_version":c.config_version,"config_warning":self.warning.load(Ordering::Acquire),"config_warning_detail":warning_detail,"providers":providers,"servers":servers,
            "routes":c.routes,"usage_totals":self.db.usage_totals(None,now())?,"policy":c.policy,"lock_screen_opt_in":crate::lock_screen_opt_in(&self.db,now()),
            "hotkeys":{"emergency":emergency,"spotlight":spotlight},"retention":c.retention,"voice":c.voice,"voice_status":self.voice_status()?,
            "whisper_has_secret":self.secrets.get_secret("whisper","api_key")?.is_some(),
            "update_status":self.update_status(now()),"updates":c.updates,"shortcuts":c.shortcuts,"stage":c.stage,"autostart":autostart,"pending_update":self.pending_update()}),
        )
    }
    fn skills(&self) -> Result<Value> {
        self.skills.discover()?;
        let records = MemorySkillRegistryStore(self.db.clone()).list()?;
        Ok(Value::Array(records.into_iter().map(|s|json!({"skill_id":s.index.id,"name":s.index.name,"description":s.index.description,
            "source":if s.source==pet_skills::SkillSource::Builtin{"builtin"}else{"user_local"},"version":s.version,"content_sha256":s.content_sha256,"enabled":s.enabled,
            "trust_level":s.trust_level,"requested_permissions":s.requested_permissions,"required_tools":s.required_tools})).collect()))
    }
    pub async fn admin(&self, command: Admin) -> Result<Value> {
        use Admin::*;
        let _lock = self.admin.lock().await;
        self.gateway("workspace.admin", None, &Value::Null)?;
        let c = self.current();
        let at = now();
        match command {
            Settings => return self.settings(&c).await,
            SaveProvider { provider: p } => {
                if let Some(old) = c.providers.get(&p.id) {
                    if old.endpoint != p.endpoint || old.protocol != p.protocol {
                        if self.secrets.get_secret(&p.id, "api_key")?.is_some() {
                            return Err("更改端点前请删除旧密钥".into());
                        }
                        if c.routes.allow_paid_fallback && c.routes.fallback.as_ref() == Some(&p.id)
                        {
                            return Err("请先关闭付费降级".into());
                        }
                    }
                }
                self.change(|c| {
                    c.providers.insert(p.id.clone(), *p);
                })?;
            }
            DeleteProvider { id } => {
                c.providers.get(&id).ok_or("模型不存在")?;
                if c.routes.fallback.as_ref() == Some(&id) {
                    self.db.revoke_grant("workspace-paid")?;
                }
                self.secrets.delete_secret(&id, "api_key")?;
                self.change(|c| {
                    c.providers.remove(&id);
                    let r = &mut c.routes;
                    if r.fallback.as_ref() == Some(&id) {
                        r.allow_paid_fallback = false
                    }
                    for v in [&mut r.fast, &mut r.strong, &mut r.fallback] {
                        if v.as_ref() == Some(&id) {
                            *v = None
                        }
                    }
                })?;
            }
            ProbeProvider { id } => {
                let provider = self.provider(c.providers.get(&id).ok_or("模型不存在")?)?;
                let token = self.active.lock().unwrap().child_token();
                let result = provider.health_check(token).await;
                return Ok(
                    json!({"descriptor":provider.descriptor(),"healthy":result.is_ok(),"error":result.err().map(|e|e.to_string())}),
                );
            }
            SaveRoutes { routes } => {
                let mut candidate = c.clone();
                candidate.routes = routes.clone();
                self.validate(&candidate)?;
                if routes.allow_paid_fallback {
                    let id = routes.fallback.as_ref().ok_or("请选择备用模型")?;
                    c.providers.get(id).ok_or("模型不存在")?;
                    self.db.save_grant(&PermissionGrantRecord {
                        id: "workspace-paid".into(),
                        scope_type: GrantScope::PaidFallbackOptIn,
                        scope_pattern: id.clone(),
                        risk_level: RiskLevel::L2,
                        decision: GrantDecision::Allow,
                        note: None,
                        expires_at_ms: None,
                        created_at_ms: at,
                    })?;
                } else {
                    self.db.revoke_grant("workspace-paid")?;
                }
                self.change(|c| c.routes = routes)?;
            }
            Secret { target, value } => {
                if let SecretTarget::Server(id) = &target {
                    if !c.servers.contains_key(id) {
                        return Err("服务器不存在".into());
                    }
                    self.disconnect(id).await?;
                }
                let (id, kind): (&str, &str) = match target {
                    SecretTarget::Provider(id) => {
                        (&c.providers.get(&id).ok_or("模型不存在")?.id, "api_key")
                    }
                    SecretTarget::Server(id) => {
                        let s = c.servers.get(&id).ok_or("服务器不存在")?;
                        (&s.id, s.auth.as_deref().ok_or("未选择认证方式")?)
                    }
                    SecretTarget::Whisper => ("whisper", "api_key"),
                };
                if let Some(v) = value {
                    if v.trim().is_empty() || v.chars().any(char::is_control) {
                        return Err("凭据无效".into());
                    }
                    self.secrets.set_secret(id, kind, v.as_bytes())?
                } else {
                    self.secrets.delete_secret(id, kind)?;
                }
                return Ok(json!({"has_secret":self.secrets.get_secret(id,kind)?.is_some()}));
            }
            ReadSoul { id } => return self.soul(&id, None),
            SaveSoul { id, markdown } => return self.soul(&id, Some(markdown)),
            RestoreSoul { id } => return self.soul(&id, Some(builtin(&id)?.into())),
            Memories { conflicts } => return Ok(json!(self.db.dashboard_memories(conflicts)?)),
            MemorySearch { query, pet_id } => {
                self.gateway("memory_search", None, &json!({"query":query}))?;
                return Ok(json!(self.db.memory_search(
                    &query,
                    Visibility::IncludeLocalOnly,
                    pet_id.as_deref(),
                    100
                )?));
            }
            MemoryCorrect { id, content } => {
                return Ok(json!(self.db.correct_memory(&id, &content, at)?))
            }
            MemoryPin { id, pinned } => self.db.set_pinned(&id, pinned, at)?,
            MemoryDelete { id } => self.db.delete_memory(&id, at)?,
            ResolveConflict { id } => self.db.resolve_conflict(&id, at)?,
            MemorySqlQuery { sql } => {
                self.gateway("memory_sql_query", None, &json!({"sql":sql}))?;
                let out = self
                    .db
                    .execute_readonly_sql(&sql, SandboxCallerScope::LocalOnlyLlm);
                crate::audit(
                    &self.db,
                    "sql",
                    pet_memory::Severity::Info,
                    "dashboard read-only query",
                    json!({"allowed":out.is_ok()}),
                )?;
                return Ok(json!(out?));
            }
            Timeline { verification_class } => {
                let (runs, calls) = self.db.timeline(verification_class)?;
                return Ok(
                    Redactor::default().redact_json(&json!({"task_runs":runs,"tool_calls":calls}))
                );
            }
            Audit { category } => {
                return Ok(Redactor::default().redact_json(&json!(self
                    .db
                    .recent_audit_events(category.as_deref().unwrap_or(""), 200)?)))
            }
            SavePolicy { policy } => self.change(|c| c.policy = policy)?,
            Skills => return self.skills(),
            Skill { id, action } => {
                match action {
                    SkillAction::Review => self.skills.mark_reviewed(&id),
                    SkillAction::Trust => self.skills.mark_trusted(&id),
                    SkillAction::Reset => self.skills.reset_trust(&id),
                    SkillAction::Enable => self.skills.enable(&id),
                    SkillAction::Disable => self.skills.disable(&id),
                }?;
            }
            ImportSkill { package } => self.skills.import_skill(&package)?,
            ExportSkill { id } => return Ok(json!(self.skills.export_skill(&id)?)),
            SaveServer { mut server } => {
                if let Some(old) = c.servers.get(&server.id) {
                    if let Some(k) = &old.auth {
                        if (old.endpoint != server.endpoint || old.auth != server.auth)
                            && self.secrets.get_secret(&server.id, k)?.is_some()
                        {
                            return Err("更改端点前请删除旧凭据".into());
                        }
                    }
                }
                server.server_reviewed = false;
                server.read_only.clear();
                self.disconnect(&server.id).await?;
                self.change(|c| {
                    c.servers.insert(server.id.clone(), server);
                })?;
            }
            ReviewServer {
                id,
                server_reviewed,
                read_only,
            } => {
                let mut s = c.servers.get(&id).ok_or("服务器不存在")?.clone();
                s.server_reviewed = server_reviewed;
                s.read_only = if server_reviewed { read_only } else { vec![] };
                self.disconnect(&id).await?;
                self.change(|c| {
                    c.servers.insert(id, s);
                })?;
            }
            DeleteServer { id } => {
                let s = c.servers.get(&id).ok_or("服务器不存在")?;
                self.disconnect(&id).await?;
                if let Some(k) = &s.auth {
                    self.secrets.delete_secret(&id, k)?;
                }
                self.change(|c| {
                    c.servers.remove(&id);
                })?;
            }
            ProbeServer { id } => {
                return self
                    .connect(c.servers.get(&id).ok_or("服务器不存在")?)
                    .await
            }
            SaveRetention { days } => self.change(|c| c.retention = days)?,
            Prune => {
                let [a, b, d] = c.retention;
                return Ok(json!(self
                    .db
                    .prune_expired_telemetry(&RetentionPolicy::new(a, b, d)?, at)?));
            }
            ExportMemories => {
                let bundle = self
                    .db
                    .export_memories(PortableFormat::Json, Visibility::IncludeLocalOnly)?;
                validate_export_bundle_clean(&bundle)?;
                return Ok(json!(bundle));
            }
            ImportMemories { bundle } => {
                validate_export_bundle_clean(&bundle)?;
                return Ok(json!(self.db.import_memories(
                    &bundle,
                    PortableFormat::Json,
                    at
                )?));
            }
            Backup => {
                let name = format!("manual-{}.db", uid());
                self.db
                    .backup_database(self.root.join("backups").join(&name))?;
                return Ok(json!(name));
            }
            Backups => return Ok(json!(self.backups()?)),
            Diagnostics => {
                // Positive allowlist only. No free-form configuration, logs, paths or IDs.
                let text = serde_json::to_string_pretty(
                    &json!({"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,
                    "config_version":c.config_version,"providers":c.providers.len(),"servers":c.servers.len(),"usage_totals":self.db.usage_totals(None,at)?}),
                )?;
                validate_diagnostic_bundle_clean(&text)?;
                return Ok(json!(text));
            }
            SaveVoice { voice } => {
                if !voice.tts_enabled {
                    self.tts_stop();
                }
                if voice.base_url != c.voice.base_url
                    && self.secrets.get_secret("whisper", "api_key")?.is_some()
                {
                    return Err("更改端点前请删除旧密钥".into());
                }
                self.change(|c| c.voice = voice)?;
            }
            SaveUpdates { updates } => self.change(|c| c.updates = updates)?,
            SetUpdateReminder { version, action } => self.update_reminder(&version, action, at)?,
            SaveStage { stage } => return Ok(json!(self.save_stage(stage)?)),
            SetAutostart { enabled } => {
                self.platform.set_autostart(enabled).await?;
                return Ok(
                    json!({"autostart": self.platform.get_autostart().await.unwrap_or(false)}),
                );
            }
            DismissRollback => {
                crate::release::confirm_startup_healthy(&self.root, true)?;
                self.set_pending_update(None);
                return Ok(json!({"cleared": true}));
            }
        }
        Ok(Value::Null)
    }
    pub(super) fn backups(&self) -> Result<Vec<String>> {
        let root = self.root.join("backups");
        let mut names = vec![];
        if root.try_exists()? {
            for item in fs::read_dir(&root)? {
                let e = item?;
                if let Ok(name) = e.file_name().into_string() {
                    if name.ends_with(".db")
                        && e.file_type()?.is_file()
                        && root.join(format!("{name}.sha256")).is_file()
                    {
                        names.push(name)
                    }
                }
            }
        }
        names.sort();
        Ok(names)
    }
    pub async fn maintain(&self, cmd: Maintenance) -> Result<()> {
        let _lock = self.admin.lock().await;
        self.gateway("workspace.maintenance", None, &Value::Null)?;
        let plan = match &cmd {
            Maintenance::FactoryWipe {
                confirmation,
                delete_pets,
                delete_skills,
            } => Some(FactoryWipePlan::confirmed(
                confirmation,
                *delete_pets,
                *delete_skills,
            )?),
            Maintenance::Restore { name } => {
                if !self.backups()?.contains(name) {
                    return Err("备份不存在".into());
                }
                None
            }
            Maintenance::RollbackUpdate => {
                if crate::release::read_pending_marker(&self.root)?.is_none() {
                    return Err("没有可回滚的待确认更新".into());
                }
                None
            }
        };
        self.emergency();
        let mut runtime = self.runtime.lock().await;
        let _budget = self.budget.lock().await;
        runtime.tools = Default::default();
        runtime.planner = None;
        runtime.cancel_pending().await?;
        if !self.db.pending_snapshots()?.is_empty() {
            return Err("请先恢复桌面干预".into());
        }
        match cmd {
            Maintenance::Restore { name } => {
                pet_memory::restore_database(
                    self.root.join("backups").join(name),
                    self.root.join("data/memory.db"),
                )?;
                self.stopped.store(true, Ordering::Release);
                return Ok(());
            }
            Maintenance::RollbackUpdate => {
                crate::release::rollback_pending_update(&self.root, &self.db)?;
                self.set_pending_update(None);
                self.stopped.store(true, Ordering::Release);
                return Ok(());
            }
            Maintenance::FactoryWipe { .. } => {}
        }
        self.stopped.store(true, Ordering::Release);
        self.db.close_for_wipe()?;
        for step in plan.ok_or("确认失败")?.steps() {
            match step {
                WipeStep::Delete("data/memory.db*") => {
                    for f in fs::read_dir(self.root.join("data"))? {
                        let f = f?;
                        if f.file_name().to_string_lossy().starts_with("memory.db")
                            && f.file_type()?.is_file()
                        {
                            fs::remove_file(f.path())?
                        }
                    }
                }
                WipeStep::Delete(dir) => {
                    let path = self.root.join(dir);
                    if path.try_exists()? {
                        if !path.canonicalize()?.starts_with(self.root.canonicalize()?)
                            || path.is_symlink()
                        {
                            return Err("拒绝删除外部目录".into());
                        }
                        fs::remove_dir_all(path)?
                    }
                }
                WipeStep::PurgeAppSecrets => {
                    self.secrets.purge_all_app_secrets()?;
                }
                WipeStep::StopTasks | WipeStep::RestartSetup => {}
            }
        }
        Ok(())
    }
}
