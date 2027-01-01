use super::*;
use std::io::Write;
use std::path::Path;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub mode: InterventionMode,
    pub max_rung: Rung,
    pub volume_dim_percent: u8,
    pub grace_seconds: u32,
    pub allow_media_pause: bool,
    pub allow_minimize: bool,
    pub allow_overlay: bool,
    pub allow_lock_screen: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            mode: InterventionMode::Standard,
            max_rung: Rung::R2,
            volume_dim_percent: 50,
            grace_seconds: 300,
            allow_media_pause: false,
            allow_minimize: false,
            allow_overlay: true,
            allow_lock_screen: false,
        }
    }
}

impl Policy {
    pub(super) fn director(&self) -> DirectorPolicy {
        DirectorPolicy {
            mode: self.mode,
            custom: CustomPolicy {
                max_rung: self.max_rung,
                allow_minimize: self.allow_minimize,
                allow_lock_screen: self.allow_lock_screen,
            },
            custom_grace_ms: i64::from(self.grace_seconds) * 1000,
            volume_dim_percent: self.volume_dim_percent,
            allow_media_pause: self.allow_media_pause,
            allow_overlay: self.allow_overlay,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HermesSettings {
    pub enabled: bool,
    pub pet_profiles: BTreeMap<String, String>,
    pub voice_auto_send: bool,
    pub voice_auto_tts: bool,
    pub voice_remote_disclosed: bool,
    pub mcp_bridge_enabled: bool,
}

fn valid_hermes_key(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn valid_hermes_profile(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl HermesSettings {
    pub(super) fn validate(&self) -> Result<()> {
        for (pet_id, profile) in &self.pet_profiles {
            if !valid_hermes_key(pet_id) || !valid_hermes_profile(profile) {
                return Err("Hermes 宠物或智能体标识无效".into());
            }
        }
        Ok(())
    }
}

fn default_spotlight_hotkey() -> String {
    pet_platform::DEFAULT_SPOTLIGHT_HOTKEY.to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutSettings {
    #[serde(default = "default_spotlight_hotkey")]
    pub spotlight: String,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            spotlight: default_spotlight_hotkey(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettings {
    pub auto_check: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto_check: true }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub config_version: u32,
    pub policy: Policy,
    pub retention: [u16; 3],
    #[serde(default)]
    pub updates: UpdateSettings,
    #[serde(default)]
    pub shortcuts: ShortcutSettings,
    #[serde(default)]
    pub stage: StageSettings,
    #[serde(default)]
    pub stage_anchor: Option<pet_platform::StageAnchor>,
    #[serde(default)]
    pub hermes: HermesSettings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            config_version: pet_core::CURRENT_CONFIG_VERSION,
            policy: Default::default(),
            retention: [90, 90, 180],
            updates: Default::default(),
            shortcuts: Default::default(),
            stage: Default::default(),
            stage_anchor: None,
            hermes: Default::default(),
        }
    }
}

pub(super) fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_replace(path, bytes, true)
}

pub(super) fn atomic_replace(path: &Path, bytes: &[u8], backup: bool) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or("目录无效")?)?;
    let tmp = path.with_extension(format!("{}.tmp", uid()));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if backup && path.try_exists()? {
            let mut bak = path.as_os_str().to_owned();
            bak.push(".bak");
            let copy = tmp.with_extension("bak");
            fs::copy(path, &copy)?;
            fs::rename(copy, bak)?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(result?)
}

fn migrate_v1_to_v2(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.entry("updates".to_owned())
            .or_insert_with(|| json!({ "auto_check": true }));
        obj.insert("config_version".to_owned(), json!(2));
    }
    value
}

fn migrate_v2_to_v3(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.entry("stage")
            .or_insert_with(|| json!(StageSettings::default()));
        obj.entry("stage_anchor").or_insert(Value::Null);
        obj.insert("config_version".to_owned(), json!(3));
    }
    value
}

fn migrate_v3_to_v4(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        // Drop legacy self-built AI/voice/MCP-client keys (backup already saved on disk).
        for legacy in ["providers", "routes", "servers", "voice"] {
            obj.remove(legacy);
        }
        obj.entry("hermes".to_owned())
            .or_insert_with(|| json!(HermesSettings::default()));
        obj.insert("config_version".to_owned(), json!(4));
    }
    value
}

fn salvage_config(value: &Value) -> Config {
    let mut cfg = Config::default();
    if let Some(obj) = value.as_object() {
        if let Some(v) = obj.get("policy") {
            if let Ok(policy) = serde_json::from_value(v.clone()) {
                cfg.policy = policy;
            }
        }
        if let Some(v) = obj.get("retention") {
            if let Ok(days) = serde_json::from_value::<[u16; 3]>(v.clone()) {
                if RetentionPolicy::new(days[0], days[1], days[2]).is_ok() {
                    cfg.retention = days;
                }
            }
        }
        if let Some(v) = obj.get("updates") {
            if let Ok(updates) = serde_json::from_value(v.clone()) {
                cfg.updates = updates;
            }
        }
        if let Some(v) = obj.get("shortcuts") {
            if let Ok(shortcuts) = serde_json::from_value::<ShortcutSettings>(v.clone()) {
                if pet_platform::HotkeySpec::parse(&shortcuts.spotlight).is_ok() {
                    cfg.shortcuts = shortcuts;
                }
            }
        }
        if let Some(v) = obj.get("stage") {
            if let Ok(stage) = serde_json::from_value::<StageSettings>(v.clone()) {
                if stage.validate().is_ok() {
                    cfg.stage = stage;
                }
            }
        }
        if let Some(v) = obj.get("hermes") {
            if let Ok(hermes) = serde_json::from_value::<HermesSettings>(v.clone()) {
                if hermes.validate().is_ok() {
                    cfg.hermes = hermes;
                }
            }
        }
    }
    cfg
}

impl Workspace {
    pub(super) fn current(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    fn set_warning(&self, detail: Option<String>) {
        self.warning.store(detail.is_some(), Ordering::Release);
        *self.warning_detail.write().unwrap() = detail;
    }

    pub(super) fn load(&self) -> Result<()> {
        let path = self.root.join("config/app.json");
        if !path.try_exists()? {
            return self.change(|_| {});
        }
        let raw = fs::read(&path)?;
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            self.set_warning(Some(
                "配置文件 JSON 语法损坏，已使用默认值（原文件未覆盖）".into(),
            ));
            return Ok(());
        };
        let version = value.get("config_version").and_then(Value::as_u64);
        match version {
            Some(v) if v > u64::from(pet_core::CURRENT_CONFIG_VERSION) => {
                self.config_too_new.store(true, Ordering::Release);
                self.set_warning(Some(format!(
                    "配置文件版本 v{v} 高于当前应用支持的版本 v{}，已拒绝写入以防损坏，请升级应用",
                    pet_core::CURRENT_CONFIG_VERSION
                )));
                Ok(())
            }
            Some(v @ 1..=3) => {
                let bak = path.with_extension(format!("json.v{v}.bak"));
                if !bak.try_exists()? {
                    atomic_replace(&bak, &raw, false)?;
                }
                let v2 = if v == 1 {
                    migrate_v1_to_v2(value)
                } else {
                    value
                };
                let v3 = if v <= 2 { migrate_v2_to_v3(v2) } else { v2 };
                let migrated = migrate_v3_to_v4(v3);
                if let Ok(c) = serde_json::from_value::<Config>(migrated.clone()) {
                    if self.validate(&c).is_ok() {
                        atomic(&path, &serde_json::to_vec_pretty(&c)?)?;
                        *self.config.write().unwrap() = c;
                        self.set_warning(None);
                        return Ok(());
                    }
                }
                let salvaged = salvage_config(&migrated);
                if self.validate(&salvaged).is_ok() {
                    *self.config.write().unwrap() = salvaged;
                }
                self.set_warning(Some(
                    "旧版配置部分字段无效，已安全降级默认值（原文件已保留）".into(),
                ));
                Ok(())
            }
            Some(v) if v == u64::from(pet_core::CURRENT_CONFIG_VERSION) => {
                if let Ok(c) = serde_json::from_value::<Config>(value.clone()) {
                    if self.validate(&c).is_ok() {
                        *self.config.write().unwrap() = c;
                        self.set_warning(None);
                        return Ok(());
                    }
                }
                let salvaged = salvage_config(&value);
                if self.validate(&salvaged).is_ok() {
                    *self.config.write().unwrap() = salvaged;
                }
                self.set_warning(Some(
                    "配置存在未知或损坏字段，已降级为安全默认值并保留原文件".into(),
                ));
                Ok(())
            }
            _ => {
                self.set_warning(Some(
                    "配置文件版本缺失或无效，已使用默认值（原文件已保留）".into(),
                ));
                Ok(())
            }
        }
    }

    pub(super) fn change(&self, edit: impl FnOnce(&mut Config)) -> Result<()> {
        self.running()?;
        if self.config_too_new.load(Ordering::Acquire) {
            return Err("配置文件版本高于当前应用，拒绝覆盖，请先升级应用".into());
        }
        let mut state = self.config.write().unwrap();
        let mut next = state.clone();
        edit(&mut next);
        self.validate(&next)?;
        let path = self.root.join("config/app.json");
        if self.warning.load(Ordering::Acquire) {
            fs::copy(&path, path.with_extension(format!("{}.invalid", uid())))?;
        }
        atomic(&path, &serde_json::to_vec_pretty(&next)?)?;
        *state = next;
        self.set_warning(None);
        Ok(())
    }

    pub(super) fn validate(&self, c: &Config) -> Result<()> {
        c.stage.validate()?;
        c.hermes.validate()?;
        if c.stage_anchor.as_ref().is_some_and(|a| !a.valid()) {
            return Err("显示器或桌宠位置无效".into());
        }
        let [a, b, d] = c.retention;
        RetentionPolicy::new(a, b, d)?;
        if c.config_version != pet_core::CURRENT_CONFIG_VERSION
            || c.policy.volume_dim_percent > 100
            || !(1..=86400).contains(&c.policy.grace_seconds)
        {
            return Err("配置参数无效".into());
        }
        pet_platform::HotkeySpec::parse(&c.shortcuts.spotlight)
            .map_err(|e| format!("快捷对话快捷键无效：{e}"))?;
        let value = serde_json::to_value(c)?;
        let sanitized = Redactor::json_with(&value, &|s| {
            let neutral = s.replace(['\\', '/'], "|");
            if Redactor::default().redact(&neutral) != neutral
                || s.to_lowercase().contains("bearer ")
            {
                String::new()
            } else {
                s.to_owned()
            }
        });
        if sanitized != value {
            return Err("配置中禁止包含凭据".into());
        }
        Ok(())
    }
}
