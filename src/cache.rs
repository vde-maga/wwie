//! Cache da estimativa de créditos e sidecar de override.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    pub start: f64,
    pub source: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    entries: HashMap<String, Entry>,
}

fn cache_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("wwie").join("credits.json"))
}

pub fn sidecar_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.wwie.json", path.display()))
}

fn key(path: &Path) -> String {
    let meta = fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    format!("{}|{size}|{mtime}", canonical.display())
}

fn load() -> Store {
    let Some(file) = cache_file() else {
        return Store::default();
    };
    let Ok(raw) = fs::read_to_string(&file) else {
        return Store::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn get(path: &Path) -> Option<Entry> {
    load().entries.remove(&key(path))
}

pub fn put(path: &Path, entry: Entry) -> Result<()> {
    let Some(file) = cache_file() else {
        return Ok(());
    };
    let mut store = load();
    store.entries.insert(key(path), entry);
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| anyhow!("não consigo criar {}: {e}", dir.display()))?;
    }
    let raw = serde_json::to_string_pretty(&store)?;
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, raw)?;
    fs::rename(&tmp, &file)?;
    Ok(())
}

/// Override manual guardado ao lado do filme: `filme.mkv.wwie.json`.
pub fn read_sidecar(path: &Path) -> Result<Option<f64>> {
    let side = sidecar_path(path);
    let Ok(raw) = fs::read_to_string(&side) else {
        return Ok(None);
    };
    #[derive(Deserialize)]
    struct Side {
        credits_start: f64,
    }
    let parsed: Side = serde_json::from_str(&raw)
        .map_err(|e| anyhow!("{}: JSON inválido ({e})", side.display()))?;
    Ok(Some(parsed.credits_start))
}
