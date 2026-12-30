use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Component};

pub(crate) const MAIN: &str = "SKILL.md";
pub(crate) fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or(Error::Unsafe)
}

pub(crate) fn checked(path: &Path, dir: bool) -> Result<PathBuf> {
    if path.to_str().is_none() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Error::Unsafe);
    }
    let path = std::path::absolute(path)?;
    for part in path.ancestors() {
        let meta = fs::symlink_metadata(part)?;
        if meta.is_symlink() || (part == path && if dir { !meta.is_dir() } else { !meta.is_file() })
        {
            return Err(Error::Unsafe);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(Error::Unsafe);
            }
        }
    }
    Ok(path.canonicalize()?)
}

pub(crate) fn reference(s: &str) -> Result<()> {
    let (dir, file) = s.split_once('/').ok_or(Error::Unsafe)?;
    let (stem, ext) = file.rsplit_once('.').ok_or(Error::Unsafe)?;
    if !safe_id(stem) || !matches!((dir, ext), ("references", "md") | ("templates", "json")) {
        return Err(Error::Unsafe);
    }
    Ok(())
}

pub(crate) fn tree(root: &Path) -> Result<Vec<String>> {
    let mut refs = Vec::new();
    for e in fs::read_dir(checked(root, true)?)? {
        let p = e?.path();
        match name(&p)? {
            MAIN => {
                checked(&p, false)?;
            }
            dir @ ("references" | "templates") => {
                for item in fs::read_dir(checked(&p, true)?)? {
                    let item = item?.path();
                    reject_binary(&item)?;
                    let rel = format!("{dir}/{}", name(&item)?);
                    reference(&rel)?;
                    checked(&item, false)?;
                    if fs::symlink_metadata(&item)?.len() > 32768 {
                        return Err(Error::Unsafe);
                    }
                    refs.push(rel);
                }
            }
            _ => {
                reject_binary(&p)?;
                return Err(Error::Unsafe);
            }
        }
    }
    Ok(refs)
}

fn reject_binary(path: &Path) -> Result<()> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if matches!(
            ext.to_ascii_lowercase().as_str(),
            "exe" | "ps1" | "bat" | "sh" | "cmd" | "dll" | "so" | "dylib"
        ) {
            return Err(Error::Executable);
        }
    }
    Ok(())
}

pub(crate) fn read(root: &Path, rel: &str) -> Result<String> {
    let limit = if rel == MAIN {
        128 * 1024
    } else {
        reference(rel)?;
        32 * 1024
    };
    let root = checked(root, true)?;
    let path = checked(&root.join(rel), false)?;
    if !path.starts_with(root) {
        return Err(Error::Unsafe);
    }
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    let text = String::from_utf8(data).map_err(|_| Error::Unsafe)?;
    validate_text(rel, &text)?;
    Ok(text)
}

pub(crate) fn validate_text(rel: &str, text: &str) -> Result<()> {
    if text.contains('\0') || text.len() > if rel == MAIN { 131072 } else { 32768 } {
        return Err(Error::Unsafe);
    }
    if rel.ends_with(".json") && serde_json::from_str::<serde_json::Value>(text).is_err() {
        return Err(Error::Invalid);
    }
    Ok(())
}
