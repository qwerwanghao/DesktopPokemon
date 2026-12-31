//! [V1-Must] Read-only, user-selected assets. A scan never grants future access.
use pet_core::{InterventionMode, RiskLevel};
use pet_security::{
    PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource, Rung,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 25 * 1024 * 1024;
const MANIFEST_LIMIT: u64 = 256 * 1024;
type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Serialize, Deserialize)]
pub struct PetPackManifest {
    pack_id: String,
    pack_version: String,
    min_app_version: String,
    display_name: String,
    render_mode: String,
    glb_path: Option<String>,
    soul_path: String,
    scale_multiplier: f64,
    camera_framing_height: f64,
    animation_map: BTreeMap<String, String>,
    expression_map: BTreeMap<String, String>,
    skill_bindings: Bindings,
    signature_colors: Colors,
}
#[derive(Debug, Serialize, Deserialize)]
struct Bindings {
    primary: String,
    secondary: String,
    utility: String,
}
#[derive(Debug, Serialize, Deserialize)]
struct Colors {
    primary: String,
    accent: String,
    outline: String,
}
#[derive(Debug, Serialize)]
pub struct Rejection {
    pack_id: String,
    reason: String,
}
#[derive(Default, Debug, Serialize)]
pub struct Inventory {
    available: Vec<PetPackManifest>,
    rejected: Vec<Rejection>,
}

// Numeric identifiers precede text, shorter numeric strings sort first.
// A release follows its prereleases. Build metadata never affects precedence.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identifier<'a> {
    Number(usize, &'a str),
    Text(&'a str),
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Version<'a>([Identifier<'a>; 3], bool, Vec<Identifier<'a>>);
fn version(value: &str) -> Result<Version<'_>> {
    let invalid = || "无效 SemVer".to_string();
    let valid =
        |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
    let id = |s| {
        if !valid(s) {
            return Err(invalid());
        }
        if s.bytes().all(|c| c.is_ascii_digit()) {
            if s.len() > 1 && s.starts_with('0') {
                return Err(invalid());
            }
            Ok(Identifier::Number(s.len(), s))
        } else {
            Ok(Identifier::Text(s))
        }
    };
    let mut base = value;
    if let Some((v, build)) = value.split_once('+') {
        if !build.split('.').all(valid) {
            return Err(invalid());
        }
        base = v;
    }
    let mut pre = Vec::new();
    if let Some((v, suffix)) = base.split_once('-') {
        pre = suffix.split('.').map(id).collect::<Result<_>>()?;
        base = v;
    }
    let core = base.split('.').map(id).collect::<Result<Vec<_>>>()?;
    if core.iter().any(|n| matches!(n, Identifier::Text(_))) {
        return Err(invalid());
    }
    Ok(Version(
        core.try_into().map_err(|_| invalid())?,
        pre.is_empty(),
        pre,
    ))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
fn io_error(e: io::Error) -> String {
    e.to_string()
}
fn confined(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut p = root.to_owned();
    for part in relative.split(['/', '\\']) {
        if part.is_empty() || part.ends_with(['.', ' ']) || part.contains([':', '\0']) {
            return Err("拒绝路径穿越或非法路径".into());
        }
        p.push(part);
    }
    let canonical = p.canonicalize().map_err(io_error)?;
    if !canonical.starts_with(root) {
        return Err("符号链接越界".into());
    }
    Ok(canonical)
}
fn regular(path: PathBuf) -> Result<File> {
    if !path.is_file() {
        return Err("不是普通文件".into());
    }
    File::open(path).map_err(io_error)
}
fn bounded(file: File, limit: u64, msg: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > limit {
        return Err(msg.into());
    }
    Ok(bytes)
}
const ACTIONS: [&str; 12] = [
    "idle",
    "walk",
    "bounce_happy",
    "petted",
    "sleepy",
    "sleep",
    "angry",
    "surprised",
    "charge",
    "cast_primary",
    "cast_secondary",
    "peek_cursor",
];
const FACES: [&str; 8] = [
    "neutral",
    "happy",
    "proud_smug",
    "angry",
    "sleepy",
    "surprised",
    "casting",
    "sulking",
];
impl PetPackManifest {
    fn validate(&self, id: &str, app: &str) -> Result<()> {
        if self.pack_id != id {
            return Err("pack_id 与目录不匹配".into());
        }
        version(&self.pack_version)?;
        if version(&self.min_app_version)? > version(app)? {
            return Err(format!("版本不兼容，最低要求 {}", self.min_app_version));
        }
        if self.render_mode != "glb" {
            return Err("外部包仅支持 glb 模式".into());
        }
        let h = self.scale_multiplier * self.camera_framing_height;
        if !(self.scale_multiplier > 0. && h > 0. && h.is_finite()) {
            return Err("无效比例或构图高度".into());
        }
        let b = &self.skill_bindings;
        let c = &self.signature_colors;
        if [&self.display_name, &b.primary, &b.secondary, &b.utility]
            .iter()
            .any(|s| s.trim().is_empty())
            || [&c.primary, &c.accent, &c.outline].iter().any(|s| {
                s.len() != 7
                    || !s.starts_with('#')
                    || !s[1..].bytes().all(|x| x.is_ascii_hexdigit())
            })
            || self
                .animation_map
                .iter()
                .any(|(k, v)| !ACTIONS.contains(&k.as_str()) || v.trim().is_empty())
            || self
                .expression_map
                .iter()
                .any(|(k, v)| !FACES.contains(&k.as_str()) || v.trim().is_empty())
        {
            return Err("名称、映射、技能或 #RRGGBB 颜色无效".into());
        }
        Ok(())
    }
}

fn inspect(root: &Path, id: &str, app: &str, load: bool) -> Result<(PetPackManifest, Vec<u8>)> {
    if !valid_id(id) {
        return Err("非法 pack_id".into());
    }
    let dir = confined(root, id)?;
    if dir != root.join(id) {
        return Err("拒绝重定向包目录".into());
    }
    let json = regular(confined(&dir, "pet.json")?)?;
    let manifest: PetPackManifest =
        serde_json::from_slice(&bounded(json, MANIFEST_LIMIT, "pet.json 过大")?)
            .map_err(|e| format!("pet.json 无效 {e}"))?;
    manifest.validate(id, app)?;
    let path = manifest
        .glb_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or("缺失 glb_path")?;
    if !path.to_ascii_lowercase().ends_with(".glb") {
        return Err("glb_path 需指向 .glb".into());
    }
    let mut file = regular(confined(&dir, path)?)?;
    if !confined(&dir, &manifest.soul_path)?.is_file() {
        return Err("soul_path 不是普通文件".into());
    }
    let large = "GLB 超过 25 MiB";
    if file.metadata().map_err(io_error)?.len() > LIMIT {
        return Err(large.into());
    }
    let bytes = if load {
        bounded(file, LIMIT, large)?
    } else {
        let mut header = [0; 4];
        file.read_exact(&mut header).map_err(|_| "GLB 头截断")?;
        header.to_vec()
    };
    if !bytes.starts_with(b"glTF") {
        return Err("GLB 魔数错误".into());
    }
    Ok((manifest, bytes))
}

fn root(db: &pet_memory::MemoryDb, tool: &str) -> Result<Option<PathBuf>> {
    let decision = PermissionGateway::new(db).evaluate(&PermissionRequest {
        source: PermissionSource::Scheduler,
        principal: "pet-stage",
        tool_id: tool,
        target_scope: "packs/pets",
        args: &serde_json::Value::Null,
        skill_trust: Default::default(),
        mcp_server_reviewed: false,
        mcp_read_only: None,
        risk: RiskLevel::L0,
        rung: Rung::R0,
        mode: InterventionMode::Standard,
        custom: Default::default(),
        focus_or_fullscreen_dnd: false,
        now_ms: crate::now(),
    });
    if decision != PermissionDecision::Allowed {
        return Err("无权读取宠物包".into());
    }
    let base = pet_platform::app_data_dir()
        .canonicalize()
        .map_err(io_error)?;
    let path = base.join("packs").join("pets");
    if !path.try_exists().map_err(io_error)? {
        return Ok(None);
    }
    if path.canonicalize().map_err(io_error)? != path {
        return Err("拒绝重定向 packs/pets".into());
    }
    Ok(Some(path))
}
pub fn list(db: &pet_memory::MemoryDb, app: &str) -> Result<Inventory> {
    let Some(root) = root(db, "pet_packs_list")? else {
        return Ok(Inventory::default());
    };
    scan(&root, app)
}
fn scan(root: &Path, app: &str) -> Result<Inventory> {
    let mut inventory = Inventory::default();
    for entry in fs::read_dir(root).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        if entry.file_type().map_err(io_error)?.is_file() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        match inspect(root, &id, app, false) {
            Ok((manifest, _)) => inventory.available.push(manifest),
            Err(reason) => inventory.rejected.push(Rejection {
                pack_id: id,
                reason,
            }),
        }
    }
    inventory
        .available
        .sort_by(|a, b| a.pack_id.cmp(&b.pack_id));
    Ok(inventory)
}
pub fn load(db: &pet_memory::MemoryDb, app: &str, id: &str) -> Result<(PetPackManifest, Vec<u8>)> {
    inspect(
        &root(db, "pet_pack_load_glb")?.ok_or("宠物包目录不存在")?,
        id,
        app,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    fn fixture(change: impl FnOnce(&mut Value)) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("fox");
        fs::create_dir(&p).unwrap();
        let mut m = json!({"pack_id":"fox","display_name":"Fox","pack_version":"1.0.0","min_app_version":"0.1.0",
        "scale_multiplier":1,"camera_framing_height":2.5,"animation_map":{},"expression_map":{},
        "render_mode":"glb","glb_path":"fox.glb","soul_path":"soul.md",
        "skill_bindings":{"primary":"bolt","secondary":"wave","utility":"dash"},
        "signature_colors":{"primary":"#ffffff","accent":"#012345","outline":"#AABBCC"}});
        change(&mut m);
        fs::write(p.join("pet.json"), m.to_string()).unwrap();
        fs::write(p.join("soul.md"), "fox").unwrap();
        fs::write(p.join("fox.glb"), b"glTFdata").unwrap();
        root
    }
    fn read(root: &tempfile::TempDir) -> Result<(PetPackManifest, Vec<u8>)> {
        inspect(&root.path().canonicalize().unwrap(), "fox", "0.1.0", true)
    }
    #[test]
    fn scans_and_rechecks_magic_on_load() {
        let root = fixture(|_| {});
        assert_eq!(
            scan(&root.path().canonicalize().unwrap(), "0.1.0")
                .unwrap()
                .available
                .len(),
            1
        );
        assert_eq!(read(&root).unwrap().1, b"glTFdata");
        fs::write(root.path().join("fox/fox.glb"), b"bad!").unwrap();
        assert_eq!(read(&root).unwrap_err(), "GLB 魔数错误");
        let listing = scan(&root.path().canonicalize().unwrap(), "0.1.0").unwrap();
        assert_eq!(listing.rejected[0].reason, "GLB 魔数错误");
        assert!(listing.available.is_empty());
    }
    #[test]
    fn versions() {
        let root = fixture(|m| m["min_app_version"] = json!("0.10.0"));
        assert!(read(&root).unwrap_err().contains("版本不兼容"));
        assert!(version("1.0.0-alpha.2").unwrap() < version("1.0.0-alpha.10").unwrap());
        assert!(version("1.0.0-rc.1").unwrap() < version("1.0.0").unwrap());
        assert!(version("1.0.0+local").unwrap() == version("1.0.0").unwrap());
        for v in ["01.0.0", "1.2", "1.2.3-01", "1.2.3+", "1.2.3-a..b"] {
            assert!(version(v).is_err());
        }
    }
    #[test]
    fn rejects_invalid_manifest_fields() {
        for (field, value) in [
            ("pack_id", json!("other")),
            ("pack_version", json!("v1")),
            ("display_name", json!("  ")),
            ("render_mode", json!("script")),
            ("camera_framing_height", json!(-1)),
            ("scale_multiplier", json!(0)),
            ("animation_map", json!({"missing":"Idle"})),
            ("expression_map", json!({"happy":" "})),
            (
                "skill_bindings",
                json!({"primary":"a","secondary":"","utility":"b"}),
            ),
            (
                "signature_colors",
                json!({"primary":"#ffffff","accent":"#123456","outline":"bad"}),
            ),
        ] {
            let pack = fixture(|m| m[field] = value);
            assert!(read(&pack).is_err(), "{field}");
        }
    }
    #[test]
    fn traversal() {
        for path in [
            "../fox.glb",
            "C:\\fox.glb",
            "/fox.glb",
            "..\\fox.glb",
            "a\0.glb",
            "\\\\server\\fox.glb",
        ] {
            assert_eq!(
                read(&fixture(|m| m["glb_path"] = json!(path))).unwrap_err(),
                "拒绝路径穿越或非法路径"
            );
        }
        assert_eq!(
            read(&fixture(|m| m["soul_path"] = json!("../soul.md"))).unwrap_err(),
            "拒绝路径穿越或非法路径"
        );
    }
    #[cfg(unix)]
    #[test]
    fn symlink_escape() {
        let root = fixture(|m| m["glb_path"] = json!("link.glb"));
        fs::write(root.path().join("outside.glb"), b"glTF").unwrap();
        std::os::unix::fs::symlink("../outside.glb", root.path().join("fox/link.glb")).unwrap();
        assert_eq!(read(&root).unwrap_err(), "符号链接越界");
        let root = fixture(|_| {});
        let file = root.path().join("fox/pet.json");
        fs::rename(&file, root.path().join("outside.json")).unwrap();
        std::os::unix::fs::symlink("../outside.json", file).unwrap();
        assert_eq!(read(&root).unwrap_err(), "符号链接越界");
    }
    #[test]
    fn size_limit() {
        let root = fixture(|_| {});
        let f = File::options()
            .write(true)
            .open(root.path().join("fox/fox.glb"))
            .unwrap();
        f.set_len(LIMIT).unwrap();
        assert_eq!(read(&root).unwrap().1.len() as u64, LIMIT);
        f.set_len(LIMIT + 1).unwrap();
        assert_eq!(read(&root).unwrap_err(), "GLB 超过 25 MiB");
    }
    #[test]
    fn missing_path() {
        let root = fixture(|m| {
            m.as_object_mut().unwrap().remove("glb_path");
        });
        assert_eq!(read(&root).unwrap_err(), "缺失 glb_path");
    }
}
