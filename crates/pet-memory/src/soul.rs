//! [V1-Must] Watch the containing directory so editor rename/replace works.
use crate::{changed, sha256, MemoryDb, MemoryError, Result};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::Path,
    sync::{mpsc, Arc, RwLock},
    thread,
    time::Duration,
};

pub const PIKACHU: &str = include_str!("../../../assets-builtin/souls/pikachu/soul.md");
pub const GENGAR: &str = include_str!("../../../assets-builtin/souls/gengar/soul.md");
const SECTIONS: [&str; 6] = [
    "核心人格",
    "说话风格与口癖",
    "健康督促策略",
    "招牌技能映射",
    "行为边界",
    "离线本地台词库",
];
const POOLS: [&str; 5] = [
    "drink_water",
    "stand_up",
    "look_away",
    "cheat_caught",
    "welcome_back",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(serde::Serialize)]
pub struct Frontmatter {
    pub pet_id: String,
    pub display_name: String,
    pub soul_version: u32,
    pub species: String,
    pub default_intervention_style: String,
    pub max_prompt_chars: usize,
}

#[derive(Debug)]
pub struct Soul {
    pub meta: Frontmatter,
    pub prompt: String,
    pub dialogue: BTreeMap<String, Vec<String>>,
    pub soul_sha256: String,
}

impl Soul {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| MemoryError::Invalid("soul UTF-8"))?
            .replace("\r\n", "\n");
        let (header, body) = text
            .trim_start_matches('\u{feff}')
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .ok_or(MemoryError::Invalid("frontmatter delimiters"))?;
        let meta: Frontmatter = serde_yaml_ng::from_str(header)?;
        if meta.soul_version == 0
            || !(1..=6000).contains(&meta.max_prompt_chars)
            || [
                &meta.pet_id,
                &meta.display_name,
                &meta.species,
                &meta.default_intervention_style,
            ]
            .iter()
            .any(|v| v.trim().is_empty())
            || !meta
                .pet_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(MemoryError::Invalid("soul frontmatter values"));
        }
        if body.chars().count() > meta.max_prompt_chars || text.contains('\0') {
            return Err(MemoryError::Invalid("soul prompt size or NUL"));
        }
        let mut sections = BTreeMap::<&str, String>::new();
        let mut current = None;
        for line in body.lines().map(str::trim) {
            if let Some(key) = line.strip_prefix("## ") {
                if sections.insert(key, String::new()).is_some() {
                    return Err(MemoryError::Invalid("duplicate soul section"));
                }
                current = Some(key);
            } else if let Some(section) = current.and_then(|k| sections.get_mut(k)) {
                section.push_str(line);
                section.push('\n');
            }
        }
        if SECTIONS
            .iter()
            .any(|s| sections.get(s).is_none_or(|v| v.trim().is_empty()))
        {
            return Err(MemoryError::Invalid("missing or empty soul section"));
        }
        let mut dialogue = BTreeMap::<String, Vec<String>>::new();
        let mut pool = None;
        for line in sections["离线本地台词库"].lines() {
            if let Some(key) = line.strip_prefix("### ") {
                pool = Some(key);
            } else if let (Some(key), Some(text)) = (pool, line.strip_prefix("- ")) {
                if !text.trim().is_empty() {
                    dialogue
                        .entry(key.into())
                        .or_default()
                        .push(text.trim().into());
                }
            }
        }
        if POOLS.iter().any(|p| !dialogue.contains_key(*p)) {
            return Err(MemoryError::Invalid("missing offline dialogue"));
        }
        Ok(Self {
            meta,
            prompt: body.trim().into(),
            dialogue,
            soul_sha256: sha256(bytes),
        })
    }

    fn load(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?.take(65537).read_to_end(&mut bytes)?;
        if bytes.len() > 65536 {
            return Err(MemoryError::Invalid("soul file exceeds 64 KiB"));
        }
        Self::parse(&bytes)
    }
}

#[derive(Clone)]
pub struct SoulStatus {
    pub snapshot: Arc<Soul>,
    pub error: Option<String>,
}

pub struct SoulStore {
    status: Arc<RwLock<SoulStatus>>,
    watcher: Option<RecommendedWatcher>,
    worker: Option<thread::JoinHandle<()>>,
}

fn persist(db: Option<&MemoryDb>, soul: &Soul) -> Result<()> {
    if let Some(db) = db {
        changed(db.write()?.execute(
            "UPDATE pets SET soul_sha256=?1,updated_at_ms=CAST(unixepoch('subsec')*1000 AS INTEGER)
            WHERE pet_id=?2",
            [&soul.soul_sha256, &soul.meta.pet_id],
        )?)?;
    }
    Ok(())
}

// The non-recursive watch already scopes events to one directory. Compare
// only filenames so Windows verbatim and ordinary parent paths agree.
fn matches_event_file(target: &Path, event: &Path, ignore_case: bool) -> bool {
    let (Some(target), Some(event)) = (target.file_name(), event.file_name()) else {
        return false;
    };
    if target == event {
        return true;
    }
    ignore_case
        && matches!((target.to_str(), event.to_str()), (Some(a), Some(b)) if a.to_lowercase() == b.to_lowercase())
}

impl SoulStore {
    /// Pass a database with an existing pet row to persist every accepted hash.
    /// None is useful for the standalone preview CLI.
    pub fn watch(path: impl AsRef<Path>, db: Option<Arc<MemoryDb>>) -> Result<Self> {
        let path = path.as_ref().canonicalize()?;
        let watched = path.clone();
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if let Ok(e) = &event {
                if matches!(e.kind, EventKind::Access(_))
                    || !e
                        .paths
                        .iter()
                        .any(|path| matches_event_file(&watched, path, cfg!(windows)))
                {
                    return;
                }
            }
            let _ = tx.send(event.map(|_| ()));
        })?;
        watcher.watch(
            path.parent().ok_or(MemoryError::Invalid("soul path"))?,
            RecursiveMode::NonRecursive,
        )?;
        let initial = Soul::load(&path)?;
        persist(db.as_deref(), &initial)?;
        let id = initial.meta.pet_id.clone();
        let status = Arc::new(RwLock::new(SoulStatus {
            snapshot: Arc::new(initial),
            error: None,
        }));
        let shared = status.clone();
        let worker = thread::Builder::new()
            .name("soul-reload".into())
            .spawn(move || {
                while let Ok(mut event) = rx.recv() {
                    while let Ok(next) = rx.recv_timeout(Duration::from_millis(500)) {
                        event = next
                    }
                    let result = (|| {
                        event?;
                        let soul = Soul::load(&path)?;
                        if soul.meta.pet_id != id {
                            return Err(MemoryError::Invalid("pet_id changed"));
                        }
                        persist(db.as_deref(), &soul)?;
                        Ok(soul)
                    })();
                    let mut state = shared.write().unwrap_or_else(|e| e.into_inner());
                    match result {
                        Ok(soul) => {
                            *state = SoulStatus {
                                snapshot: Arc::new(soul),
                                error: None,
                            }
                        }
                        Err(e) => state.error = Some(e.to_string()),
                    }
                }
            })?;
        Ok(Self {
            status,
            watcher: Some(watcher),
            worker: Some(worker),
        })
    }

    pub fn status(&self) -> SoulStatus {
        self.status
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Drop for SoulStore {
    fn drop(&mut self) {
        drop(self.watcher.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::matches_event_file;
    use std::path::Path;

    #[test]
    fn only_target_filename_matches_in_watched_directory() {
        let target = Path::new(r"\\?\C:\用户\皮卡丘").join("soul.md");
        let directory = Path::new(r"C:\用户\皮卡丘");
        let renamed = directory.join("SOUL.Md");
        assert!(matches_event_file(&target, &renamed, true));
        assert!(!matches_event_file(&target, &renamed, false));
        for ignore_case in [true, false] {
            assert!(matches_event_file(
                &target,
                &directory.join("soul.md"),
                ignore_case
            ));
            for sibling in ["soul.md.tmp", "other.md", "my-soul.md"] {
                assert!(!matches_event_file(
                    &target,
                    &directory.join(sibling),
                    ignore_case
                ));
            }
        }
    }
}
