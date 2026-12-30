use pet_security::*;
use pet_skills::*;
use std::{collections::HashSet, fs, path::PathBuf, sync::Arc};
const ID: &str = "health-hydration-coach";
const TEXT: &str = include_str!("../../../assets-builtin/skills/health-hydration-coach/SKILL.md");
fn tools() -> HashSet<String> {
    [
        "confirm_drink",
        "rule_create_or_update",
        "memory_get_health_stats",
        "memory_sql_query",
    ]
    .map(String::from)
    .into()
}
fn fixture() -> (
    tempfile::TempDir,
    PathBuf,
    SkillRegistry,
    Arc<InMemorySkillRegistryStore>,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("builtin").join(ID);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("SKILL.md"), TEXT).unwrap();
    let store = Arc::new(InMemorySkillRegistryStore::default());
    let reg = SkillRegistry::new(
        dir.path().join("builtin"),
        dir.path().join("user"),
        store.clone(),
    );
    (dir, path, reg, store)
}
#[test]
fn real_builtins_and_gateway() {
    let (dir, _, _, store) = fixture();
    let reg = SkillRegistry::new(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("assets-builtin/skills"),
        dir.path().join("user"),
        store,
    );
    reg.discover().unwrap();
    assert_eq!(reg.index().unwrap().len(), 4);
    for i in reg.index().unwrap() {
        let a = reg.activate(&i.id, &tools()).unwrap();
        assert!(a.body.contains("soul.md"));
        assert_eq!(a.trust, SkillTrustLevel::Trusted);
    }
    assert!(matches!(
        reg.activate(ID, &HashSet::new()),
        Err(Error::MissingTool)
    ));
    let a = reg.match_trigger("喝水", &tools()).unwrap().unwrap();
    let store = InMemoryGrantStore::default();
    let decision = a.evaluate(
        &PermissionGateway::new(&store),
        PermissionRequest {
            source: PermissionSource::Agent,
            principal: "agent",
            skill_trust: Default::default(),
            mcp_server_reviewed: false,
            mcp_read_only: None,
            tool_id: "write",
            target_scope: "file",
            args: &serde_json::json!({}),
            risk: pet_core::RiskLevel::L2,
            rung: Rung::R0,
            mode: pet_core::InterventionMode::Standard,
            custom: Default::default(),
            focus_or_fullscreen_dnd: false,
            now_ms: 1,
        },
    );
    assert!(
        matches!(decision,PermissionDecision::RequiresApproval(p) if p.source==PermissionSource::Skill&&p.principal==ID)
    );
}
#[test]
fn tamper_including_invalid_bytes() {
    for bytes in [
        format!("{TEXT}\n").into_bytes(),
        vec![255],
        vec![0],
        vec![32; 131073],
    ] {
        let (_dir, path, reg, store) = fixture();
        reg.discover().unwrap();
        fs::write(path.join("SKILL.md"), bytes).unwrap();
        assert!(reg.activate(ID, &tools()).is_err());
        assert!(reg.index().unwrap().is_empty());
        assert_eq!(
            store.get(ID).unwrap().unwrap().trust_level,
            SkillTrustLevel::Untrusted
        );
        assert_eq!(store.events.lock().unwrap()[0].severity, "warn");
    }
}
#[test]
fn references_and_import() {
    let (_dir, path, reg, _) = fixture();
    for (p, text) in [("references/a.md", "说明"), ("templates/a.json", "{}")] {
        let file = path.join(p);
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    reg.discover().unwrap();
    for rel in [
        "../SKILL.md",
        "/references/a.md",
        "references/../a.md",
        "references/..\\a.md",
        "references/a\0.md",
        "templates/a.md",
    ] {
        assert!(reg.load_reference(ID, rel).is_err());
    }
    assert_eq!(reg.load_reference(ID, "references/a.md").unwrap(), "说明");
    assert_eq!(reg.load_reference(ID, "templates/a.json").unwrap(), "{}");
    let pkg = reg.export_skill(ID).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(InMemorySkillRegistryStore::default());
    let dest = SkillRegistry::new(dir.path().join("empty"), dir.path(), store.clone());
    dest.import_skill(&pkg).unwrap();
    dest.discover().unwrap();
    let r = store.get(ID).unwrap().unwrap();
    assert_eq!(
        (r.source, r.enabled, r.trust_level),
        (SkillSource::UserLocal, false, SkillTrustLevel::Untrusted)
    );
    assert!(dest.enable(ID).is_err());
    dest.mark_reviewed(ID).unwrap();
    assert!(dest.index().unwrap().is_empty());
    dest.enable(ID).unwrap();
    assert_eq!(dest.index().unwrap().len(), 1);
    dest.disable(ID).unwrap();
    assert!(dest.index().unwrap().is_empty());
    fs::write(path.join("references/a.md"), "changed").unwrap();
    assert!(matches!(reg.activate(ID, &tools()), Err(Error::Tampered)));
}
#[test]
fn invalid_packages() {
    for ext in ["exe", "PS1", "bat", "sh", "cmd", "dll", "so", "dylib"] {
        let (_dir, path, reg, _) = fixture();
        fs::write(path.join(format!("payload.{ext}")), "").unwrap();
        assert!(matches!(reg.discover(), Err(Error::Executable)));
    }
    let (_dir, path, reg, _) = fixture();
    fs::create_dir(path.join("references")).unwrap();
    fs::write(path.join("references/a.md"), vec![32; 32769]).unwrap();
    assert!(reg.discover().is_err());
    for (from, to) in [
        (ID, "../bad"),
        ("1.0.0", "abc"),
        ("fast_banter", "bad"),
        ("L1", "L9"),
    ] {
        assert!(parse(&TEXT.replace(from, to)).is_err());
    }
}
#[cfg(unix)]
#[test]
fn symlinks() {
    use std::os::unix::fs::symlink;
    for rel in ["SKILL.md", "references", "references/a.md", ""] {
        let (dir, path, reg, _) = fixture();
        fs::create_dir(path.join("references")).unwrap();
        fs::write(path.join("references/a.md"), "x").unwrap();
        let p = if rel.is_empty() { path } else { path.join(rel) };
        let outside = dir.path().join("outside");
        fs::rename(&p, &outside).unwrap();
        symlink(outside, p).unwrap();
        assert!(reg.discover().is_err());
    }
}
