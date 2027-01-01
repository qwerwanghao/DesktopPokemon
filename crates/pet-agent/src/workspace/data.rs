use super::*;

/// Only the Dashboard is authorized to submit this tagged contract.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Admin {
    Settings,
    Timeline {
        verification_class: Option<VerificationClass>,
    },
    Audit {
        category: Option<String>,
    },
    SavePolicy {
        policy: Policy,
    },
    SaveHermes {
        hermes: HermesSettings,
    },
    SaveRetention {
        days: [u16; 3],
    },
    Prune,
    ExportCoreData,
    Backup,
    Backups,
    Diagnostics,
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

impl Workspace {
    async fn settings(&self, c: &Config) -> Result<Value> {
        let [emergency, spotlight] = *self.hotkeys.lock().unwrap();
        let autostart = self.platform.get_autostart().await.unwrap_or(false);
        let warning_detail = self.warning_detail.read().unwrap().clone();
        Ok(json!({
            "config_version": c.config_version,
            "config_warning": self.warning.load(Ordering::Acquire),
            "config_warning_detail": warning_detail,
            "policy": c.policy,
            "hermes": c.hermes,
            "lock_screen_opt_in": crate::lock_screen_opt_in(&self.db, now()),
            "hotkeys": { "emergency": emergency, "spotlight": spotlight },
            "retention": c.retention,
            "update_status": self.update_status(now()),
            "updates": c.updates,
            "shortcuts": c.shortcuts,
            "stage": c.stage,
            "autostart": autostart,
            "pending_update": self.pending_update(),
        }))
    }

    pub async fn admin(&self, command: Admin) -> Result<Value> {
        use Admin::*;
        let _lock = self.admin.lock().await;
        self.gateway("workspace.admin", &Value::Null)?;
        let c = self.current();
        let at = now();
        match command {
            Settings => return self.settings(&c).await,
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
            SaveHermes { hermes } => {
                self.change(|c| c.hermes = hermes)?;
                return Ok(json!(self.hermes_settings()));
            }
            SaveRetention { days } => self.change(|c| c.retention = days)?,
            Prune => {
                let [a, b, d] = c.retention;
                return Ok(json!(self
                    .db
                    .prune_expired_telemetry(&RetentionPolicy::new(a, b, d)?, at)?));
            }
            ExportCoreData => {
                let bundle = self.db.export_core_data()?;
                validate_export_bundle_clean(&bundle)?;
                return Ok(json!(bundle));
            }
            Backup => {
                let name = format!("manual-{}.db", uid());
                self.db
                    .backup_database(self.root.join("backups").join(&name))?;
                return Ok(json!(name));
            }
            Backups => return Ok(json!(self.backups()?)),
            Diagnostics => {
                let text = serde_json::to_string_pretty(&json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "os": std::env::consts::OS,
                    "config_version": c.config_version,
                    "hermes_enabled": c.hermes.enabled,
                    "mcp_bridge_enabled": c.hermes.mcp_bridge_enabled,
                }))?;
                validate_diagnostic_bundle_clean(&text)?;
                return Ok(json!(text));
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
        self.gateway("workspace.maintenance", &Value::Null)?;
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
                    self.purge_legacy_secrets()?;
                }
                WipeStep::StopTasks | WipeStep::RestartSetup => {}
            }
        }
        Ok(())
    }
}
