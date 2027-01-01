//! [V1-Must] Row types and fixed prepared statements share one column list.
//! Identifiers below are compile-time tokens. No dynamic table or column API.
use crate::{redact, MemoryDb, MemoryError, Result, TextRedactor};
use pet_core::{InterventionMode, PresenceState, RiskLevel, RouteTier, VerificationClass};
use rusqlite::{params, types::Value as Sql, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

trait Field: Sized {
    fn encode(&self, r: &dyn TextRedactor) -> Result<Sql>;
    fn decode(row: &Row<'_>, key: &str) -> Result<Self>;
}

impl<T: Field> Field for Option<T> {
    fn encode(&self, r: &dyn TextRedactor) -> Result<Sql> {
        self.as_ref().map(|v| v.encode(r)).unwrap_or(Ok(Sql::Null))
    }
    fn decode(row: &Row<'_>, key: &str) -> Result<Self> {
        if row.get_ref(key)?.data_type() == rusqlite::types::Type::Null {
            Ok(None)
        } else {
            Ok(Some(T::decode(row, key)?))
        }
    }
}

impl Field for Value {
    fn encode(&self, r: &dyn TextRedactor) -> Result<Sql> {
        Ok(Sql::Text(serde_json::to_string(&redact::json(self, r))?))
    }
    fn decode(row: &Row<'_>, key: &str) -> Result<Self> {
        Ok(serde_json::from_str(&row.get::<_, String>(key)?)?)
    }
}

impl Field for String {
    fn encode(&self, r: &dyn TextRedactor) -> Result<Sql> {
        Ok(Sql::Text(r.redact(self)))
    }
    fn decode(row: &Row<'_>, key: &str) -> Result<Self> {
        Ok(row.get(key)?)
    }
}

// Paths are host configuration, never sent to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPath(pub String);
impl Field for LocalPath {
    fn encode(&self, _: &dyn TextRedactor) -> Result<Sql> {
        Ok(Sql::Text(self.0.clone()))
    }
    fn decode(row: &Row<'_>, key: &str) -> Result<Self> {
        Ok(Self(row.get(key)?))
    }
}

macro_rules! numeric {
    ($($ty:ty),*)=>{$(
        impl Field for $ty {
            fn encode(&self,_:&dyn TextRedactor)->Result<Sql>{Ok(Sql::from(*self))}
            fn decode(row:&Row<'_>,key:&str)->Result<Self>{Ok(row.get(key)?)}
        }
    )*}
}
numeric!(f64, i64, bool);

macro_rules! enumeration {
    ($($ty:ty),*)=>{$(
        impl Field for $ty {
            fn encode(&self,_:&dyn TextRedactor)->Result<Sql>{
                match serde_json::to_value(self)? {
                    Value::String(s)=>Ok(Sql::Text(s)),
                    _=>Err(MemoryError::Invalid("enum encoding"))
                }
            }
            fn decode(row:&Row<'_>,key:&str)->Result<Self>{
                Ok(serde_json::from_value(Value::String(row.get(key)?))?)
            }
        }
    )*}
}
macro_rules! choices {
    ($($name:ident { $($v:ident),+ })*) => {$(
        #[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq)]
        #[serde(rename_all="snake_case")]
        pub enum $name { $($v),+ }
        enumeration!($name);
    )*}
}
choices! {
    RenderMode{Procedural,Glb}
    Channel{Spotlight,Bubble,Dashboard,VoicePtt}
    Role{User,Assistant,System}
    RuleType{DrinkWater,StandUp,LookAway,CustomSchedule,CustomCondition}
    Origin{UserPrompt,RuleTrigger,VoicePtt,Skill,Recovery}
    TaskStatus{Pending,Running,AwaitingPermission,Verifying,Completed,CompletedWithFallback,Failed,Cancelled,Interrupted}
    RunStatus{Running,AwaitingPermission,Verifying,Completed,CompletedWithFallback,Failed,Cancelled,Interrupted}
    Decision{Allowed,ApprovedOnce,ApprovedRule,Denied,Downgraded}
    CallStatus{Running,Succeeded,Failed,Cancelled,Skipped}
    ActionType{VolumeAdjust,MediaPause,WindowMinimize,RestOverlay}
    Severity{Info,Warn,Error,Critical}
}
enumeration!(
    VerificationClass,
    RiskLevel,
    PresenceState,
    RouteTier,
    InterventionMode
);

macro_rules! conflict {
    (append, $key:ident, $($col:ident),*)=>{""};
    (update, $key:ident, $($col:ident),*)=>{
        concat!(" ON CONFLICT(",stringify!($key),") DO UPDATE SET ",stringify!($key),"=excluded.",stringify!($key),
            $(",",stringify!($col),"=excluded.",stringify!($col)),*)
    }
}
macro_rules! repository {
    ($ty:ident, $table:ident, $save:ident, $get:ident, $mode:ident, $key:ident, {$($col:ident:$field:ty),+ $(,)?}) => {
        #[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
        pub struct $ty {
            pub $key:String,
            $(pub $col:$field),+
        }

        impl $ty {
            fn decode(row:&Row<'_>)->Result<Self> {
                Ok(Self{$key:row.get(stringify!($key))?,$($col:Field::decode(row,stringify!($col))?),+})
            }

            fn persist(value:&Self, conn:&rusqlite::Connection, r:&dyn TextRedactor)->Result<()> {
                if value.$key.trim().is_empty() || r.redact(&value.$key)!=value.$key {
                    return Err(MemoryError::Invalid("record key"))
                }
                let sql=concat!("INSERT INTO ",stringify!($table),"(",stringify!($key),$(",",stringify!($col)),+,
                    ") VALUES (?",$(repository!(@bind $col)),+,")",conflict!($mode,$key,$($col),+));
                conn.execute(sql,params![value.$key,$(value.$col.encode(r)?),+])?;
                Ok(())
            }

        }
        impl MemoryDb {
            pub fn $save(&self,value:&$ty)->Result<()> {
                $ty::persist(value,&*self.write()?,&*self.redactor)
            }
            pub fn $get(&self,id:&str)->Result<$ty> {
                let conn=self.read()?;
                let mut stmt=conn.prepare(concat!("SELECT * FROM ",stringify!($table)," WHERE ",stringify!($key),"=?1"))?;
                let mut rows=stmt.query([id])?;
                $ty::decode(rows.next()?.ok_or(MemoryError::InvalidState)?)
            }
        }
    };
    (@bind $col:ident)=>{",?"}
}

repository!(Pet,pets,save_pet,pet,update,pet_id,{
    display_name:String,render_mode:RenderMode,pack_path:LocalPath,soul_path:LocalPath,soul_sha256:String,
    is_active:bool,slot_index:i64,enabled:bool,created_at_ms:i64,updated_at_ms:i64
});
repository!(PetState,pet_state,save_pet_state,pet_state,update,pet_id,{
    valence:f64,arousal:f64,primary_emotion:String,energy:f64,bond_score:f64,curiosity:f64,boredom:f64,
    attention:f64,compliance_streak:i64,cheat_count_7d:i64,cooldowns_json:Value,last_interaction_ms:Option<i64>,updated_at_ms:i64
});
repository!(Conversation,conversations,save_conversation,conversation,update,id,{
    pet_id:String,title:Option<String>,channel:Channel,started_at_ms:i64,updated_at_ms:i64
});
repository!(Message,messages,save_message,message,update,id,{
    conversation_id:String,role:Role,content_redacted:String,route_tier:Option<RouteTier>,provider_id:Option<String>,
    token_input:i64,token_output:i64,is_offline_fallback:bool,created_at_ms:i64
});
repository!(Rule,rules,save_rule,rule,update,id,{
    rule_type:RuleType,title:String,description:Option<String>,schedule_json:Value,verification_json:Value,
    intervention_mode:Option<InterventionMode>,max_escalation_rung:i64,enabled:bool,last_triggered_ms:Option<i64>,
    next_due_ms:Option<i64>,created_by:String,created_at_ms:i64,updated_at_ms:i64
});
repository!(Task,tasks,save_task,task,update,id,{
    idempotency_key:Option<String>,origin:Origin,rule_id:Option<String>,pet_id:Option<String>,goal:String,
    status:TaskStatus,verification_class:Option<VerificationClass>,created_at_ms:i64,updated_at_ms:i64
});
repository!(TaskRun,task_runs,save_task_run,task_run,update,id,{
    task_id:String,attempt_no:i64,plan_json:Option<Value>,status:RunStatus,verification_class:Option<VerificationClass>,
    verification_detail:Option<String>,escalation_rung:i64,error_code:Option<String>,error_message:Option<String>,
    started_at_ms:i64,finished_at_ms:Option<i64>
});
repository!(ToolCall,tool_calls,save_tool_call,tool_call,update,id,{
    task_run_id:String,step_id:String,idempotency_key:Option<String>,tool_id:String,risk_level:RiskLevel,
    args_redacted_json:Value,permission_decision:Decision,status:CallStatus,output_summary_json:Option<Value>,
    verified:bool,verification_class:Option<VerificationClass>,verification_note:Option<String>,duration_ms:Option<i64>,
    error_code:Option<String>,started_at_ms:i64,finished_at_ms:Option<i64>
});
repository!(PresenceSession,presence_sessions,save_presence_session,presence_session,update,id,{
    state:PresenceState,confidence:f64,evidence_json:Value,started_at_ms:i64,ended_at_ms:Option<i64>
});
repository!(InterventionSnapshot,intervention_snapshots,save_snapshot,snapshot,update,id,{
    task_run_id:Option<String>,action_type:ActionType,before_state_json:Value,restored:bool,
    restored_at_ms:Option<i64>,restore_reason:Option<String>,created_at_ms:i64
});
repository!(AuditEvent,audit_events,append_audit_event,audit_event,append,id,{
    category:String,severity:Severity,actor:String,summary_redacted:String,metadata_json:Value,created_at_ms:i64
});

impl MemoryDb {
    pub fn timeline(
        &self,
        class: Option<VerificationClass>,
    ) -> Result<(Vec<TaskRun>, Vec<ToolCall>)> {
        let conn = self.read()?;
        let key = class.encode(&*self.redactor)?;
        let mut runs=conn.prepare("SELECT * FROM task_runs WHERE ?1 IS NULL OR verification_class=?1 ORDER BY started_at_ms DESC LIMIT 200")?;
        let mut calls=conn.prepare("SELECT * FROM tool_calls WHERE ?1 IS NULL OR verification_class=?1 ORDER BY started_at_ms DESC LIMIT 200")?;
        let runs = runs
            .query([&key])?
            .and_then(TaskRun::decode)
            .collect::<Result<_>>()?;
        let calls = calls
            .query([&key])?
            .and_then(ToolCall::decode)
            .collect::<Result<_>>()?;
        Ok((runs, calls))
    }

    pub fn update_soul(&self, id: &str, path: &str, hash: &str, now: i64) -> Result<()> {
        crate::changed(self.write()?.execute(
            "UPDATE pets SET soul_sha256=?1,soul_path=?2,updated_at_ms=?3 WHERE pet_id=?4",
            params![hash, path, now, id],
        )?)
    }

    pub fn recent_tasks(&self, limit: usize) -> Result<Vec<Task>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare("SELECT * FROM tasks ORDER BY updated_at_ms DESC LIMIT ?1")?;
        let rows = stmt
            .query([limit.min(200) as i64])?
            .and_then(Task::decode)
            .collect();
        rows
    }

    pub fn pending_snapshots(&self) -> Result<Vec<InterventionSnapshot>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare(
            "SELECT * FROM intervention_snapshots WHERE restored=0 ORDER BY created_at_ms DESC",
        )?;
        let rows = stmt
            .query([])?
            .and_then(InterventionSnapshot::decode)
            .collect();
        rows
    }
}

choices! {
    SkillSource{Builtin,UserLocal}
    SkillTrust{Untrusted,Reviewed,Trusted}
}
repository!(SkillRecord,skills_registry,save_skill_record,skill_record,update,skill_id,{
    source:SkillSource,path:LocalPath,version:String,content_sha256:String,enabled:bool,
    trust_level:SkillTrust,declared_perms_json:Value,reviewed_at_ms:Option<i64>,updated_at_ms:i64
});

// Commit a state change and its evidence in one transaction. Keep using the
// repository Field encoders, including host redaction of strings and JSON.
macro_rules! checkpoint_row {
    ($tx:expr, $r:expr, $value:ident, $table:ident, $mode:ident, $($col:ident),+) => {{
        if $value.id.trim().is_empty() || $r.redact(&$value.id) != $value.id {
            return Err(MemoryError::Invalid("record key"));
        }
        let sql=concat!("INSERT INTO ", stringify!($table), "(id", $(",",stringify!($col)),+,
            ") VALUES (?", $(repository!(@bind $col)),+, ")", conflict!($mode,id,$($col),+));
        $tx.execute(sql,params![$value.id,$($value.$col.encode($r)?),+])?;
    }};
}

impl MemoryDb {
    pub fn save_agent_checkpoint(
        &self,
        task: &Task,
        run: &TaskRun,
        event: &AuditEvent,
    ) -> Result<()> {
        if task.id != run.task_id {
            return Err(MemoryError::Invalid("task/run mismatch"));
        }
        let mut conn = self.write()?;
        let tx = crate::engine::write_tx(&mut conn)?;
        let r = &*self.redactor;
        checkpoint_row!(
            tx,
            r,
            task,
            tasks,
            update,
            idempotency_key,
            origin,
            rule_id,
            pet_id,
            goal,
            status,
            verification_class,
            created_at_ms,
            updated_at_ms
        );
        checkpoint_row!(
            tx,
            r,
            run,
            task_runs,
            update,
            task_id,
            attempt_no,
            plan_json,
            status,
            verification_class,
            verification_detail,
            escalation_rung,
            error_code,
            error_message,
            started_at_ms,
            finished_at_ms
        );
        checkpoint_row!(
            tx,
            r,
            event,
            audit_events,
            append,
            category,
            severity,
            actor,
            summary_redacted,
            metadata_json,
            created_at_ms
        );
        tx.commit()?;
        Ok(())
    }

    pub fn save_call_checkpoint(&self, call: &ToolCall, event: &AuditEvent) -> Result<()> {
        let mut conn = self.write()?;
        let tx = crate::engine::write_tx(&mut conn)?;
        let r = &*self.redactor;
        checkpoint_row!(
            tx,
            r,
            call,
            tool_calls,
            update,
            task_run_id,
            step_id,
            idempotency_key,
            tool_id,
            risk_level,
            args_redacted_json,
            permission_decision,
            status,
            output_summary_json,
            verified,
            verification_class,
            verification_note,
            duration_ms,
            error_code,
            started_at_ms,
            finished_at_ms
        );
        checkpoint_row!(
            tx,
            r,
            event,
            audit_events,
            append,
            category,
            severity,
            actor,
            summary_redacted,
            metadata_json,
            created_at_ms
        );
        tx.commit()?;
        Ok(())
    }
}

impl MemoryDb {
    pub fn recent_audit_events(&self, category: &str, limit: usize) -> Result<Vec<AuditEvent>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare(
            "SELECT * FROM audit_events WHERE (?1='' OR category=?1) ORDER BY created_at_ms DESC LIMIT ?2",
        )?;
        let rows = stmt
            .query(params![category, limit.min(200) as i64])?
            .and_then(AuditEvent::decode)
            .collect();
        rows
    }

    pub fn list_skill_records(&self) -> Result<Vec<SkillRecord>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare("SELECT * FROM skills_registry ORDER BY skill_id")?;
        let rows = stmt.query([])?.and_then(SkillRecord::decode).collect();
        rows
    }

    pub fn task_by_idempotency_key(&self, key: &str) -> Result<Option<Task>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare("SELECT * FROM tasks WHERE idempotency_key=?1")?;
        let mut rows = stmt.query([key])?;
        rows.next()?.map(Task::decode).transpose()
    }

    pub fn tool_call_by_idempotency_key(&self, key: &str) -> Result<Option<ToolCall>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare("SELECT * FROM tool_calls WHERE idempotency_key=?1")?;
        let mut rows = stmt.query([key])?;
        rows.next()?.map(ToolCall::decode).transpose()
    }

    pub fn unfinished_task_runs(&self) -> Result<Vec<TaskRun>> {
        let conn = self.read()?;
        let mut stmt=conn.prepare("SELECT * FROM task_runs WHERE status IN ('running','verifying','awaiting_permission') ORDER BY started_at_ms ASC")?;
        let rows = stmt.query([])?.and_then(TaskRun::decode).collect();
        rows
    }

    pub fn tool_calls_for_run(&self, task_run_id: &str) -> Result<Vec<ToolCall>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare("SELECT * FROM tool_calls WHERE task_run_id=?1 ORDER BY started_at_ms ASC")?;
        let rows = stmt
            .query([task_run_id])?
            .and_then(ToolCall::decode)
            .collect();
        rows
    }

    pub fn seed_pets_if_empty(&self, pets: &[Pet]) -> Result<()> {
        self.seed_or_upgrade(pets.iter(), None)
    }

    pub fn seed_workspace_pets(&self, first: &Pet, addition: &Pet, last: &Pet) -> Result<()> {
        self.seed_or_upgrade([first, addition, last], Some((first, addition, last)))
    }

    fn seed_or_upgrade<'a>(
        &self,
        pets: impl IntoIterator<Item = &'a Pet>,
        upgrade: Option<(&Pet, &Pet, &Pet)>,
    ) -> Result<()> {
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let count: i64 = tx.query_row("SELECT count(*) FROM pets", [], |row| row.get(0))?;
        if count == 0 {
            for pet in pets {
                Pet::persist(pet, &tx, &*self.redactor)?;
            }
        } else if let Some((first, addition, last)) = upgrade.filter(|_| count == 2) {
            let pair: i64 = tx.query_row(
                "SELECT count(*) FROM pets WHERE pet_id IN (?1, ?2)",
                [&first.pet_id, &last.pet_id],
                |row| row.get(0),
            )?;
            if pair != 2 || addition.pet_id == first.pet_id || addition.pet_id == last.pet_id {
                return Ok(());
            }
            // Upgrade only the previous builtin pair. Preserve custom ordering,
            // active flags, edits and timestamps. Never upsert a pre-existing pet.
            tx.execute(
                "UPDATE pets SET slot_index=? WHERE pet_id=? AND slot_index=?",
                rusqlite::params![last.slot_index, last.pet_id, addition.slot_index],
            )?;
            Pet::persist(addition, &tx, &*self.redactor)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn active_pet(&self) -> Result<Pet> {
        let conn = self.read()?;
        let mut stmt = conn.prepare("SELECT * FROM pets WHERE enabled=1 ORDER BY is_active DESC, slot_index, pet_id LIMIT 1")?;
        let mut rows = stmt.query([])?;
        Pet::decode(rows.next()?.ok_or(MemoryError::InvalidState)?)
    }

    pub fn delete_rule(&self, id: &str) -> Result<()> {
        crate::changed(
            self.write()?
                .execute("DELETE FROM rules WHERE id=?1", [id])?,
        )
    }

    // Remove all previous opt-ins, including future-dated ones. Explicit denials survive.
    pub fn replace_lock_opt_in(&self, enabled: bool, audit: &AuditEvent) -> Result<()> {
        use pet_security::{GrantScope, LOCK_SCREEN};
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let r = &*self.redactor;
        let scope = serde_json::to_value(GrantScope::LockScreenOptIn)?;
        tx.execute("DELETE FROM permission_grants WHERE scope_type=?1 AND scope_pattern=?2 AND decision='allow'",
            params![scope.as_str(), LOCK_SCREEN])?;
        if enabled {
            tx.execute("INSERT INTO permission_grants(id,scope_type,scope_pattern,risk_level,decision,created_at_ms)
                VALUES(?1,?2,?3,?4,'allow',?5)", params![audit.id,scope.as_str(),LOCK_SCREEN,RiskLevel::L1OptIn.encode(r)?,audit.created_at_ms])?;
        }
        AuditEvent::persist(audit, &tx, r)?;
        tx.commit()?;
        Ok(())
    }

    pub fn checkpoint_wal(&self) -> Result<()> {
        self.write()?
            .execute_batch("PRAGMA wal_checkpoint(PASSIVE)")?;
        Ok(())
    }

    pub fn list_rules(&self, enabled_only: bool) -> Result<Vec<Rule>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare("SELECT * FROM rules WHERE NOT ?1 OR enabled=1 ORDER BY id")?;
        let rows = stmt.query([enabled_only])?.and_then(Rule::decode).collect();
        rows
    }

    /// A missing or disabled target must leave the previous pet active.
    pub fn activate_pet(&self, id: &str, now: i64) -> Result<()> {
        let mut conn = self.write()?;
        let tx = crate::engine::write_tx(&mut conn)?;
        tx.execute(
            "UPDATE pets SET is_active=0,updated_at_ms=?1 WHERE is_active=1",
            [now],
        )?;
        crate::changed(tx.execute(
            "UPDATE pets SET is_active=1,updated_at_ms=?2 WHERE pet_id=?1 AND enabled=1",
            params![id, now],
        )?)?;
        tx.commit()?;
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodayRuleStats {
    pub rule_id: Option<String>,
    pub rule_type: Option<RuleType>,
    pub triggered: u32,
    pub user_confirmed: u32,
    pub system_inferred: u32,
    pub countdown_completed: u32,
    pub skipped: u32,
    pub unverifiable: u32,
}

impl MemoryDb {
    pub fn set_reminders_enabled(&self, enabled: bool, now: i64) -> Result<Vec<String>> {
        let mut conn = self.write()?;
        let tx = crate::engine::write_tx(&mut conn)?;
        let ids=tx.prepare("UPDATE rules SET enabled=?1,updated_at_ms=?2 WHERE rule_type IN ('drink_water','stand_up','look_away') RETURNING id")?
            .query_map(params![enabled,now],|row|row.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        tx.commit()?;
        Ok(ids)
    }

    /// Aggregate today's reminder runs per rule. Cancelled runs without a
    /// verification class (e.g. snoozed or paused) never count as triggered or done.
    pub fn today_reminder_stats(&self, day_start_ms: i64) -> Result<Vec<TodayRuleStats>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare(
            "SELECT
                t.rule_id AS rule_id,
                r.rule_type AS rule_type,
                COALESCE(SUM(CASE WHEN tr.verification_class IS NOT NULL OR tr.status IN ('running','verifying') THEN 1 ELSE 0 END), 0) AS triggered,
                COALESCE(SUM(CASE WHEN tr.verification_class = 'user_confirmed' THEN 1 ELSE 0 END), 0) AS user_confirmed,
                COALESCE(SUM(CASE WHEN tr.verification_class = 'system_inferred' THEN 1 ELSE 0 END), 0) AS system_inferred,
                COALESCE(SUM(CASE WHEN tr.verification_class = 'countdown_completed' THEN 1 ELSE 0 END), 0) AS countdown_completed,
                COALESCE(SUM(CASE WHEN tr.verification_class = 'skipped' THEN 1 ELSE 0 END), 0) AS skipped,
                COALESCE(SUM(CASE WHEN tr.verification_class = 'unverifiable' THEN 1 ELSE 0 END), 0) AS unverifiable
             FROM task_runs tr
             JOIN tasks t ON t.id = tr.task_id
             LEFT JOIN rules r ON t.rule_id = r.id
             WHERE t.origin = 'rule_trigger' AND tr.started_at_ms >= ?1
             GROUP BY t.rule_id, r.rule_type",
        )?;
        let rows = stmt
            .query([day_start_ms])?
            .and_then(|row| {
                let count = |key: &str| -> Result<u32> {
                    Ok(row.get::<_, i64>(key)?.max(0).min(i64::from(u32::MAX)) as u32)
                };
                Ok(TodayRuleStats {
                    rule_id: Field::decode(row, "rule_id")?,
                    rule_type: Field::decode(row, "rule_type")?,
                    triggered: count("triggered")?,
                    user_confirmed: count("user_confirmed")?,
                    system_inferred: count("system_inferred")?,
                    countdown_completed: count("countdown_completed")?,
                    skipped: count("skipped")?,
                    unverifiable: count("unverifiable")?,
                })
            })
            .collect();
        rows
    }
}

#[cfg(test)]
mod m6_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn skill_registry_checks_and_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = MemoryDb::open(dir.path().join("memory.db"))?;
        for (source, trust_level) in [
            (SkillSource::Builtin, SkillTrust::Trusted),
            (SkillSource::UserLocal, SkillTrust::Untrusted),
            (SkillSource::UserLocal, SkillTrust::Reviewed),
        ] {
            let r = SkillRecord {
                skill_id: "skill".into(),
                source,
                path: LocalPath("file".into()),
                version: "1.0.0".into(),
                content_sha256: "abc".into(),
                enabled: false,
                trust_level,
                declared_perms_json: json!(["L0"]),
                reviewed_at_ms: None,
                updated_at_ms: 1,
            };
            db.save_skill_record(&r)?;
            assert_eq!(db.skill_record("skill")?, r);
            assert_eq!(db.list_skill_records()?, vec![r]);
        }
        assert!(db
            .write()?
            .execute("UPDATE skills_registry SET trust_level='other'", [])
            .is_err());
        assert!(db
            .write()?
            .execute("UPDATE skills_registry SET source='other'", [])
            .is_err());
        Ok(())
    }

    #[test]
    fn today_reminder_stats_excludes_snoozed_and_preserves_updated_rule_history() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = MemoryDb::open(dir.path().join("memory.db"))?;
        let day = 1_000_000;
        db.save_rule(&Rule {
            id: "water-1".into(),
            rule_type: RuleType::DrinkWater,
            title: "喝水".into(),
            description: None,
            schedule_json: json!({"minutes": 60}),
            verification_json: json!({}),
            intervention_mode: None,
            max_escalation_rung: 4,
            enabled: true,
            last_triggered_ms: None,
            next_due_ms: None,
            created_by: "user".into(),
            created_at_ms: day,
            updated_at_ms: day,
        })?;
        // Previous day run must not appear.
        // Confirmed run today, snoozed run (cancelled with NULL verification_class), and user_prompt run.
        db.write()?.execute_batch(&format!(
            "INSERT INTO tasks(id,origin,rule_id,goal,status,verification_class,created_at_ms,updated_at_ms) VALUES
               ('t_old','rule_trigger','water-1','old','completed','user_confirmed',10,10),
               ('t_ok','rule_trigger','water-1','ok','completed','user_confirmed',{d},{d}),
               ('t_snooze','rule_trigger','water-1','snooze','cancelled',NULL,{d},{d}),
               ('t_skip','rule_trigger','water-1','skip','cancelled','skipped',{d},{d}),
               ('t_prompt','user_prompt','water-1','prompt','completed','user_confirmed',{d},{d});
             INSERT INTO task_runs(id,task_id,status,verification_class,started_at_ms,finished_at_ms) VALUES
               ('r_old','t_old','completed','user_confirmed',10,20),
               ('r_ok','t_ok','completed','user_confirmed',{d},{d}),
               ('r_snooze','t_snooze','cancelled',NULL,{d},{d}),
               ('r_skip','t_skip','cancelled','skipped',{d},{d}),
               ('r_prompt','t_prompt','completed','user_confirmed',{d},{d});",
            d = day + 1000
        ))?;
        let mut updated = db.rule("water-1")?;
        updated.schedule_json = json!({"minutes": 45});
        db.save_rule(&updated)?;
        let stats = db.today_reminder_stats(day)?;
        assert_eq!(
            stats,
            vec![TodayRuleStats {
                rule_id: Some("water-1".into()),
                rule_type: Some(RuleType::DrinkWater),
                triggered: 2,
                user_confirmed: 1,
                system_inferred: 0,
                countdown_completed: 0,
                skipped: 1,
                unverifiable: 0,
            }]
        );
        Ok(())
    }

    #[test]
    fn ordered_checkpoint_queries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = MemoryDb::open(dir.path().join("memory.db"))?;
        db.write()?.execute_batch("
        INSERT INTO tasks(id,idempotency_key,origin,goal,status,created_at_ms,updated_at_ms) VALUES('t','k','user_prompt','goal','running',1,1);
        INSERT INTO task_runs(id,task_id,status,started_at_ms) VALUES ('v','t','verifying',2),('r','t','running',1),('a','t','awaiting_permission',3),('c','t','completed',4);
        INSERT INTO tool_calls(id,task_run_id,step_id,idempotency_key,tool_id,risk_level,args_redacted_json,permission_decision,status,started_at_ms) VALUES ('two','r','2','k2','read','L0','{}','allowed','running',2),('one','r','1','k1','read','L0','{}','allowed','running',1);
        INSERT INTO rules(id,rule_type,title,schedule_json,verification_json,enabled,created_at_ms,updated_at_ms) VALUES ('a','drink_water','x','{}','{}',0,1,1),('b','stand_up','y','{}','{}',1,2,2);")?;
        assert_eq!(db.task_by_idempotency_key("k")?, Some(db.task("t")?));
        assert!(db.task_by_idempotency_key("none")?.is_none());
        assert_eq!(
            db.tool_call_by_idempotency_key("k2")?,
            Some(db.tool_call("two")?)
        );
        assert_eq!(
            db.tool_calls_for_run("r")?,
            [db.tool_call("one")?, db.tool_call("two")?]
        );
        assert_eq!(
            db.unfinished_task_runs()?,
            [db.task_run("r")?, db.task_run("v")?, db.task_run("a")?]
        );
        assert_eq!(db.list_rules(true)?, [db.rule("b")?]);
        assert_eq!(db.list_rules(false)?.len(), 2);
        Ok(())
    }
}
