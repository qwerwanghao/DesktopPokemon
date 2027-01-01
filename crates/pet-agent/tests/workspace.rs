//! [V1-Must] Streamlined Workspace service contract tests (no AI/voice/MCP-client/soul-editor).
#![cfg(target_os = "linux")]
use pet_agent::{save_reminder_rule, workspace::*, HostServices, ReminderEdit};
use pet_memory::MemoryDb;
use pet_platform::{InMemorySecretBackend, SecretBackend, SECRET_PREFIX};
use pet_security::validate_export_bundle_clean;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, sync::Arc};

struct Fixture {
    ws: Workspace,
    db: Arc<MemoryDb>,
    secrets: Arc<InMemorySecretBackend>,
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let db = Arc::new(MemoryDb::open(root.path().join("data/memory.db")).unwrap());
        let base = HostServices::new(
            db.clone(),
            Arc::new(pet_platform::mock::MockPlatformAdapter::default()),
        );
        let secrets = Arc::new(InMemorySecretBackend::default());
        let ws = Workspace::new(root.path().into(), &base, secrets.clone()).unwrap();
        Self {
            ws,
            root,
            db,
            secrets,
        }
    }

    async fn cmd(&self, v: Value) -> Result<Value> {
        self.ws.admin(serde_json::from_value(v)?).await
    }
}

#[tokio::test]
async fn hermes_settings_default_off_persist_and_reject_invalid_profiles() -> Result<()> {
    let f = Fixture::new();
    let initial = f.ws.admin(Admin::Settings).await?;
    assert_eq!(initial["config_version"], pet_core::CURRENT_CONFIG_VERSION);
    assert_eq!(initial["hermes"]["enabled"], false);
    assert_eq!(initial["hermes"]["mcp_bridge_enabled"], false);
    assert_eq!(initial["hermes"]["voice_auto_send"], false);
    assert_eq!(initial["hermes"]["voice_auto_tts"], false);
    assert_eq!(initial["hermes"]["voice_remote_disclosed"], false);
    assert_eq!(initial["hermes"]["pet_profiles"], json!({}));

    let mut profiles = BTreeMap::new();
    profiles.insert("pikachu".into(), "u76ae-u5361-u4e18".into());
    profiles.insert("gengar".into(), "default".into());
    let next = HermesSettings {
        enabled: true,
        pet_profiles: profiles,
        voice_auto_send: true,
        voice_auto_tts: false,
        voice_remote_disclosed: true,
        mcp_bridge_enabled: true,
    };
    let saved = f.ws.save_hermes_settings(next.clone())?;
    assert_eq!(saved, next);

    // Reload from disk.
    let db = Arc::new(MemoryDb::open(f.root.path().join("data/memory.db"))?);
    let base = HostServices::new(
        db,
        Arc::new(pet_platform::mock::MockPlatformAdapter::default()),
    );
    let reloaded = Workspace::new(f.root.path().into(), &base, f.secrets.clone())?;
    assert_eq!(reloaded.hermes_settings(), next);

    // Reject path-traversal, leading-dash CLI flag, or invalid profile/pet names.
    for bad_profile in [
        "../evil", "a/b", "a b", "bad.name", "", "-p", "--config", "_hidden",
    ] {
        let mut invalid = next.clone();
        invalid
            .pet_profiles
            .insert("pikachu".into(), bad_profile.into());
        assert!(
            reloaded.save_hermes_settings(invalid).is_err(),
            "should reject profile {bad_profile:?}"
        );
    }
    for bad_key in ["-x", "--pet", "_pet", ""] {
        let mut invalid = next.clone();
        invalid
            .pet_profiles
            .insert(bad_key.into(), "default".into());
        assert!(
            reloaded.save_hermes_settings(invalid).is_err(),
            "should reject pet key {bad_key:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn policy_retention_prune_export_backup_and_diagnostics() -> Result<()> {
    let f = Fixture::new();
    save_reminder_rule(
        &f.db,
        ReminderEdit::Create {
            rule_type: pet_memory::RuleType::DrinkWater,
            minutes: 45,
            title: None,
            work_schedule: None,
        },
        100,
    )?;
    f.cmd(json!({"op":"save_retention","days":[30, 90, 180]}))
        .await?;
    let pruned = f.cmd(json!({"op":"prune"})).await?;
    assert_eq!(pruned["messages"], 0);

    let bundle_val = f.cmd(json!({"op":"export_core_data"})).await?;
    let bundle = bundle_val.as_str().unwrap();
    validate_export_bundle_clean(bundle)?;
    let parsed: Value = serde_json::from_str(bundle)?;
    assert_eq!(parsed["rules"][0]["rule_type"], "drink_water");

    let backup = f.cmd(json!({"op":"backup"})).await?;
    let backup_name = backup.as_str().unwrap().to_owned();
    assert!(f
        .cmd(json!({"op":"backups"}))
        .await?
        .as_array()
        .unwrap()
        .contains(&json!(backup_name)));

    let diag_val = f.cmd(json!({"op":"diagnostics"})).await?;
    let diag: Value = serde_json::from_str(diag_val.as_str().unwrap())?;
    assert_eq!(diag["hermes_enabled"], false);
    assert_eq!(diag["mcp_bridge_enabled"], false);
    Ok(())
}

#[tokio::test]
async fn factory_wipe_requires_delete_and_purges_legacy_dpapi_entries() -> Result<()> {
    let f = Fixture::new();
    f.secrets
        .write_secret(&format!("{SECRET_PREFIX}legacy/api_key"), b"sk-old")?;
    assert!(f
        .ws
        .maintain(Maintenance::FactoryWipe {
            confirmation: "no".into(),
            delete_pets: false,
            delete_skills: false,
        })
        .await
        .is_err());
    assert!(f.root.path().join("data/memory.db").is_file());

    f.ws.maintain(Maintenance::FactoryWipe {
        confirmation: "DELETE".into(),
        delete_pets: false,
        delete_skills: false,
    })
    .await?;
    assert!(!f.root.path().join("data/memory.db").exists());
    assert!(f.secrets.list_secret_targets(SECRET_PREFIX)?.is_empty());
    assert!(f.ws.admin(Admin::Settings).await.is_err());
    Ok(())
}

#[tokio::test]
async fn restore_recovers_backup_and_stops_service() -> Result<()> {
    let f = Fixture::new();
    save_reminder_rule(
        &f.db,
        ReminderEdit::Create {
            rule_type: pet_memory::RuleType::StandUp,
            minutes: 50,
            title: None,
            work_schedule: None,
        },
        100,
    )?;
    let name = f
        .cmd(json!({"op":"backup"}))
        .await?
        .as_str()
        .unwrap()
        .to_owned();
    let rule_id = f.db.list_rules(false)?[0].id.clone();
    f.db.delete_rule(&rule_id)?;
    f.ws.maintain(Maintenance::Restore { name }).await?;
    assert!(f.ws.admin(Admin::Settings).await.is_err());
    let reopened = MemoryDb::open(f.root.path().join("data/memory.db"))?;
    assert_eq!(
        reopened.rule(&rule_id)?.rule_type,
        pet_memory::RuleType::StandUp
    );
    assert!(!fs::read_dir(f.root.path().join("backups"))?
        .collect::<Vec<_>>()
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn startup_recovery_restores_volume_and_interrupts_stale_runs() -> Result<()> {
    use pet_agent::reconcile_on_startup;
    use pet_core::VerificationClass;
    use pet_memory::{
        ActionType, InterventionSnapshot, Origin, RunStatus, Task, TaskRun, TaskStatus,
    };
    let f = Fixture::new();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    let platform = Arc::new(pet_platform::mock::MockPlatformAdapter::default());
    f.db.save_snapshot(&InterventionSnapshot {
        id: "snap-vol".into(),
        task_run_id: None,
        action_type: ActionType::VolumeAdjust,
        before_state_json: json!({"master_scalar": 0.65, "muted": false}),
        restored: false,
        restored_at_ms: None,
        restore_reason: None,
        created_at_ms: now_ms - 1000,
    })?;
    f.db.save_task(&Task {
        id: "t-stale".into(),
        idempotency_key: None,
        origin: Origin::RuleTrigger,
        rule_id: None,
        pet_id: Some("pikachu".into()),
        goal: "喝水".into(),
        status: TaskStatus::Running,
        verification_class: None,
        created_at_ms: now_ms - 2000,
        updated_at_ms: now_ms - 2000,
    })?;
    f.db.save_task_run(&TaskRun {
        id: "r-stale".into(),
        task_id: "t-stale".into(),
        attempt_no: 1,
        plan_json: None,
        status: RunStatus::Running,
        verification_class: None,
        verification_detail: None,
        escalation_rung: 1,
        error_code: None,
        error_message: None,
        started_at_ms: now_ms - 2000,
        finished_at_ms: None,
    })?;
    let services = HostServices::new(f.db.clone(), platform.clone());
    let report = reconcile_on_startup(&services).await?;
    assert_eq!(report.restored, vec!["snap-vol"]);
    assert_eq!(report.interrupted, vec!["r-stale"]);
    let run = f.db.task_run("r-stale")?;
    assert_eq!(run.status, RunStatus::Interrupted);
    assert_eq!(
        run.verification_class,
        Some(VerificationClass::Unverifiable)
    );
    assert!(f.db.pending_snapshots()?.is_empty());
    Ok(())
}
