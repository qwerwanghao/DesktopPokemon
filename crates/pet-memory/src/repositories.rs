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
        }

        impl MemoryDb {
            pub fn $save(&self,value:&$ty)->Result<()> {
                let r=&*self.redactor;
                if value.$key.trim().is_empty() || r.redact(&value.$key)!=value.$key {
                    return Err(MemoryError::Invalid("record key"))
                }
                let sql=concat!("INSERT INTO ",stringify!($table),"(",stringify!($key),$(",",stringify!($col)),+,
                    ") VALUES (?",$(repository!(@bind $col)),+,")",conflict!($mode,$key,$($col),+));
                self.write()?.execute(sql,params![value.$key,$(value.$col.encode(r)?),+])?;
                Ok(())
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
