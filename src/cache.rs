//! Cache da estimativa de créditos e sidecar de override.
//!
//! O ficheiro é versionado por duas vias: `version` cobre o formato JSON e
//! `algo` cobre a heurística. Mudar os limiares obriga a subir `ALGO`, senão
//! continuariam a ser servidas estimativas antigas.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Formato do JSON. Mudar a estrutura de `Store`/`Entry` obriga a subir isto.
const VERSION: u32 = 2;
/// Versão da heurística de deteção de créditos.
pub const ALGO: u32 = 3;

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    pub size: u64,
    pub mtime_ns: u64,
    pub start: f64,
    pub source: String,
    pub confidence: String,
    #[serde(default)]
    pub post_start: Option<f64>,
    #[serde(default)]
    pub post_end: Option<f64>,
    #[serde(default)]
    pub post_exact: bool,
    #[serde(default)]
    pub algo: u32,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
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
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    Some((meta.len(), mtime))
}

fn load() -> Store {
    let Some(file) = cache_file() else {
        return Store::default();
    };
    let Ok(raw) = fs::read_to_string(&file) else {
        return Store::default();
    };
    parse(&raw)
}

fn parse(raw: &str) -> Store {
    serde_json::from_str(raw).unwrap_or_default()
}

fn usable(entry: &Entry, size: u64, mtime: u64) -> bool {
    entry.algo == ALGO && entry.size == size && entry.mtime_ns == mtime
}

fn save(store: &Store) -> Result<()> {
    let Some(file) = cache_file() else {
        return Ok(());
    };
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| anyhow!("não consigo criar {}: {e}", dir.display()))?;
    }
    let raw = serde_json::to_string_pretty(store)?;
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, raw)?;
    fs::rename(&tmp, &file)?;
    Ok(())
}

pub fn get(path: &Path) -> Option<Entry> {
    let store = load();
    if store.version != VERSION {
        return None;
    }
    let entry = store.entries.get(&key(path))?;
    let (size, mtime) = stamp(path)?;
    if !usable(entry, size, mtime) {
        return None;
    }
    Some(entry.clone())
}

pub fn put(path: &Path, mut entry: Entry) -> Result<()> {
    let Some((size, mtime)) = stamp(path) else {
        return Ok(());
    };
    entry.size = size;
    entry.mtime_ns = mtime;
    entry.algo = ALGO;

    let mut store = load();
    store.version = VERSION;
    store.entries.insert(key(path), entry);
    // Poda: entradas de ficheiros que já não existem (ou de heurísticas antigas)
    // não servem para nada.
    store
        .entries
        .retain(|k, e| e.algo == ALGO && Path::new(k).exists());
    save(&store)
}

/// Apaga a cache inteira.
pub fn clear() -> Result<()> {
    let Some(file) = cache_file() else {
        return Ok(());
    };
    match fs::remove_file(&file) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(anyhow!("não consigo apagar {}: {e}", file.display())),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chave_nao_colide_com_barras() {
        let a = key(Path::new("/tmp/a|b.mkv"));
        let b = key(Path::new("/tmp/a"));
        assert_ne!(a, b);
    }

    #[test]
    fn cache_antiga_e_ignorada() {
        let old = r#"{"entries":{"x":{"start":1.0,"source":"bitrate"}}}"#;
        let store = parse(old);
        assert_ne!(store.version, VERSION);
        assert!(store.entries.is_empty());
    }

    #[test]
    fn entrada_de_outro_algoritmo_e_ignorada() {
        let entry = Entry {
            size: 10,
            mtime_ns: 20,
            start: 1.0,
            source: "bitrate".into(),
            confidence: "low".into(),
            post_start: None,
            post_end: None,
            post_exact: false,
            algo: ALGO,
        };
        assert!(usable(&entry, 10, 20));
        assert!(!usable(&entry, 11, 20));
        assert!(!usable(&entry, 10, 21));
        assert!(!usable(
            &Entry {
                algo: ALGO - 1,
                ..entry.clone()
            },
            10,
            20
        ));
    }
}
