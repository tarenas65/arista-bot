//! Local-only storage and safe migration for per-server collective keys.
//!
//! Stores collective keys outside the repository (default:
//! `%LOCALAPPDATA%\AristaBot\collective-keys.json`) with user-only ACL permissions
//! on Windows. Never logs, prints, or returns raw key values in errors.
//!
//! Precedence & migration guarantees:
//! - If `collective-keys.json` exists and is valid, it takes precedence over any
//!   inline keys in `accounts_rust.json`.
//! - If `collective-keys.json` does not exist and `accounts_rust.json` has inline
//!   keys, keys are copied to `collective-keys.json` (creating parent directories
//!   if needed), read back and verified byte-for-byte from the new file, and ONLY
//!   after verification succeeds are the keys stripped from `accounts_rust.json`
//!   leaving all other fields intact.
//! - If writing or verifying `collective-keys.json` fails (e.g. restricted sandbox),
//!   `accounts_rust.json` is left completely untouched and keys remain loaded in memory.

use crate::collectives::{servers_match, CollectiveConfig};
use crate::models::AccountConfig;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const KEYS_FILE_VERSION: u32 = 1;
const KEYS_FILE_NAME: &str = "collective-keys.json";
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CollectiveKeysStore {
    pub version: u32,
    pub colectivos: BTreeMap<String, String>,
    pub instancias: BTreeMap<String, String>,
}

impl Default for CollectiveKeysStore {
    fn default() -> Self {
        Self {
            version: KEYS_FILE_VERSION,
            colectivos: BTreeMap::new(),
            instancias: BTreeMap::new(),
        }
    }
}

impl CollectiveKeysStore {
    pub fn from_maps(
        collectives: &HashMap<String, CollectiveConfig>,
        accounts: &HashMap<String, AccountConfig>,
    ) -> Self {
        let mut store = Self::default();
        for (id, col) in collectives {
            let cid = id.trim();
            let key = col.key.trim();
            if !cid.is_empty() && !key.is_empty() {
                store.colectivos.insert(cid.to_string(), key.to_string());
            }
        }
        for (id, acc) in accounts {
            let aid = id.trim();
            let key = acc.collective_key.trim();
            if !aid.is_empty() && !key.is_empty() {
                store.instancias.insert(aid.to_string(), key.to_string());
            }
        }
        store
    }

    pub fn is_empty(&self) -> bool {
        self.colectivos.is_empty() && self.instancias.is_empty()
    }

    pub fn normalized(&self) -> Self {
        let mut out = Self {
            version: if self.version == 0 {
                KEYS_FILE_VERSION
            } else {
                self.version
            },
            colectivos: BTreeMap::new(),
            instancias: BTreeMap::new(),
        };
        for (k, v) in &self.colectivos {
            let kt = k.trim();
            let vt = v.trim();
            if !kt.is_empty() && !vt.is_empty() {
                out.colectivos.insert(kt.to_string(), vt.to_string());
            }
        }
        for (k, v) in &self.instancias {
            let kt = k.trim();
            let vt = v.trim();
            if !kt.is_empty() && !vt.is_empty() {
                out.instancias.insert(kt.to_string(), vt.to_string());
            }
        }
        out
    }
}

/// Resolve the default path for `collective-keys.json`:
/// `ARISTA_COLLECTIVE_KEYS_FILE` -> `%LOCALAPPDATA%\AristaBot\collective-keys.json`
/// -> `%USERPROFILE%\AppData\Local\AristaBot\collective-keys.json`
/// -> `<temp>\AristaBot\collective-keys.json`.
pub fn default_collective_keys_path() -> PathBuf {
    collective_keys_path_from_env(
        std::env::var("ARISTA_COLLECTIVE_KEYS_FILE").ok().as_deref(),
        std::env::var("LOCALAPPDATA").ok().as_deref(),
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .ok()
            .as_deref(),
    )
}

pub(crate) fn collective_keys_path_from_env(
    override_path: Option<&str>,
    local_app_data: Option<&str>,
    home_dir: Option<&str>,
) -> PathBuf {
    if let Some(v) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(v);
    }
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(lad).join("AristaBot").join(KEYS_FILE_NAME);
    }
    if let Some(home) = home_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(home)
            .join("AppData")
            .join("Local")
            .join("AristaBot")
            .join(KEYS_FILE_NAME);
    }
    std::env::temp_dir().join("AristaBot").join(KEYS_FILE_NAME)
}

pub fn load_collective_keys(path: &Path) -> Result<CollectiveKeysStore> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("No se pudo leer {:?}", path))?;
    let parsed: CollectiveKeysStore = serde_json::from_str(&text)
        .with_context(|| format!("Formato JSON inválido en {:?}", path))?;
    Ok(parsed.normalized())
}

/// Apply keys loaded from `collective-keys.json` onto in-memory collectives and accounts.
/// The external key store takes strict precedence over any inline keys in `accounts_rust.json`.
pub fn apply_collective_keys(
    keys: &CollectiveKeysStore,
    collectives: &mut HashMap<String, CollectiveConfig>,
    accounts: &mut HashMap<String, AccountConfig>,
) {
    let norm = keys.normalized();

    for (cid, col) in collectives.iter_mut() {
        if let Some(k) = norm.colectivos.get(cid) {
            col.key = k.clone();
        } else {
            col.key.clear();
        }
    }

    let col_servers: HashMap<String, String> = collectives
        .iter()
        .map(|(cid, col)| (cid.clone(), col.server_id.clone()))
        .collect();

    for (aid, acc) in accounts.iter_mut() {
        if let Some(k) = norm.instancias.get(aid) {
            acc.collective_key = k.clone();
        } else if norm.instancias.is_empty() {
            // Minimal hand-written collective-keys.json with only `colectivos`:
            // hydrate member accounts whose server_id matches their collective.
            let hydrated = acc
                .collective_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|cid| {
                    let col_srv = col_servers.get(cid)?;
                    if servers_match(&acc.server_id, col_srv) {
                        norm.colectivos.get(cid).cloned()
                    } else {
                        None
                    }
                });
            acc.collective_key = hydrated.unwrap_or_default();
        } else {
            acc.collective_key.clear();
        }
    }
}

/// Write bytes atomically via a temporary sibling file + rename, falling back to
/// direct write only if rename fails on a non-atomic filesystem.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("No se pudo crear la carpeta {:?}", parent))?;
    }
    if path.is_dir() {
        bail!("La ruta de destino {:?} es una carpeta, no un archivo", path);
    }

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("store.json");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    std::fs::write(&tmp_path, bytes)
        .with_context(|| format!("No se pudo escribir archivo temporal {:?}", tmp_path))?;

    if let Err(_rename_err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        std::fs::write(path, bytes)
            .with_context(|| format!("No se pudo guardar archivo {:?}", path))?;
    }
    Ok(())
}

/// Save `CollectiveKeysStore` to `path`, restrict permissions, and verify by
/// reading and parsing it back from disk before returning `Ok(())`.
pub fn save_collective_keys_verified(path: &Path, keys: &CollectiveKeysStore) -> Result<()> {
    let expected = keys.normalized();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let existed = parent.exists();
        std::fs::create_dir_all(parent)
            .with_context(|| format!("No se pudo crear la carpeta {:?}", parent))?;
        if !existed {
            restrict_permissions(parent, true);
        }
    }

    let json = serde_json::to_string_pretty(&expected)
        .context("No se pudo serializar el almacén de claves de colectivo")?;
    write_file_atomic(path, json.as_bytes())?;
    restrict_permissions(path, false);

    // Mandatory read-back verification before caller may strip keys from accounts_rust.json.
    let verified = load_collective_keys(path)
        .with_context(|| format!("Falló la verificación tras escribir {:?}", path))?;
    if verified != expected {
        bail!(
            "Verificación de claves de colectivo inconsistente tras escribir {:?} (colectivos={}/{}, instancias={}/{})",
            path,
            verified.colectivos.len(),
            expected.colectivos.len(),
            verified.instancias.len(),
            expected.instancias.len(),
        );
    }
    Ok(())
}

/// Strip ONLY collective keys (`colectivos[*].key` and `instancias[*].collective_key`)
/// from an existing `accounts_rust.json` payload, leaving every other field intact.
pub fn strip_inline_keys_from_store_file(store_path: &Path, raw_store_json: &str) -> Result<bool> {
    let mut val: serde_json::Value = serde_json::from_str(raw_store_json)
        .with_context(|| format!("No se pudo parsear JSON de {:?}", store_path))?;
    let mut changed = false;

    if let Some(cols) = val.get_mut("colectivos").and_then(|v| v.as_array_mut()) {
        for col in cols {
            if let Some(obj) = col.as_object_mut() {
                if let Some(k) = obj.get_mut("key") {
                    if k.as_str().is_some_and(|s| !s.is_empty()) {
                        *k = serde_json::Value::String(String::new());
                        changed = true;
                    }
                }
            }
        }
    }

    if let Some(insts) = val.get_mut("instancias").and_then(|v| v.as_array_mut()) {
        for inst in insts {
            if let Some(obj) = inst.as_object_mut() {
                if let Some(k) = obj.get_mut("collective_key") {
                    if k.as_str().is_some_and(|s| !s.is_empty()) {
                        *k = serde_json::Value::String(String::new());
                        changed = true;
                    }
                }
            }
        }
    }

    if changed {
        let updated = serde_json::to_string_pretty(&val)
            .context("No se pudo serializar accounts_rust.json sin claves")?;
        write_file_atomic(store_path, updated.as_bytes())?;
    }
    Ok(changed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySyncOutcome {
    /// Loaded keys from existing `collective-keys.json` (which took precedence).
    LoadedFromExternal { collectives: usize, instances: usize },
    /// Migrated inline keys from `accounts_rust.json` -> `collective-keys.json`,
    /// verified load from the new file, and stripped keys from `accounts_rust.json`.
    MigratedAndStripped { collectives: usize, instances: usize },
    /// No keys present anywhere yet.
    NoKeysPresent,
    /// `collective-keys.json` could not be written/verified or read; keys kept safely
    /// in memory and `accounts_rust.json` was NOT stripped.
    FallbackKeptInline(String),
}

/// Synchronize collective keys at engine startup:
/// 1. If `collective_keys_path` exists and is valid: it wins and overrides any inline keys.
/// 2. If `collective_keys_path` does NOT exist and inline keys exist in `accounts_rust.json`:
///    copy them to `collective_keys_path`, verify loading from `collective_keys_path`,
///    apply verified keys, and ONLY THEN strip inline keys from `store_path`.
pub fn load_or_migrate_collective_keys(
    store_path: &Path,
    raw_store_json: Option<&str>,
    collective_keys_path: &Path,
    collectives: &mut HashMap<String, CollectiveConfig>,
    accounts: &mut HashMap<String, AccountConfig>,
) -> KeySyncOutcome {
    if collective_keys_path.is_file() {
        match load_collective_keys(collective_keys_path) {
            Ok(external) => {
                let c_cnt = external.colectivos.len();
                let i_cnt = external.instancias.len();
                apply_collective_keys(&external, collectives, accounts);
                return KeySyncOutcome::LoadedFromExternal {
                    collectives: c_cnt,
                    instances: i_cnt,
                };
            }
            Err(e) => {
                return KeySyncOutcome::FallbackKeptInline(format!(
                    "No se pudo leer {:?} ({e}); se mantienen las claves cargadas sin modificar accounts_rust.json",
                    collective_keys_path
                ));
            }
        }
    }

    let inline = CollectiveKeysStore::from_maps(collectives, accounts);
    if inline.is_empty() {
        return KeySyncOutcome::NoKeysPresent;
    }

    if let Err(e) = save_collective_keys_verified(collective_keys_path, &inline) {
        return KeySyncOutcome::FallbackKeptInline(format!(
            "Migración de claves pospuesta ({e}); accounts_rust.json queda intacto con sus claves"
        ));
    }

    // Re-read from disk and apply to confirm exact lossless load from the new location.
    let verified = match load_collective_keys(collective_keys_path) {
        Ok(v) if v == inline.normalized() => v,
        Ok(_) => {
            return KeySyncOutcome::FallbackKeptInline(format!(
                "Verificación post-migración en {:?} no coincidió; accounts_rust.json queda intacto",
                collective_keys_path
            ));
        }
        Err(e) => {
            return KeySyncOutcome::FallbackKeptInline(format!(
                "No se pudo verificar carga desde {:?} ({e}); accounts_rust.json queda intacto",
                collective_keys_path
            ));
        }
    };

    apply_collective_keys(&verified, collectives, accounts);

    // Only now that loading from the new location succeeded, strip inline keys from accounts_rust.json.
    if let Some(raw) = raw_store_json {
        if let Err(e) = strip_inline_keys_from_store_file(store_path, raw) {
            return KeySyncOutcome::FallbackKeptInline(format!(
                "Claves copiadas y verificadas en {:?}, pero no se pudo limpiar {:?} ({e})",
                collective_keys_path, store_path
            ));
        }
    }

    KeySyncOutcome::MigratedAndStripped {
        collectives: verified.colectivos.len(),
        instances: verified.instancias.len(),
    }
}

#[cfg(windows)]
fn restrict_permissions(path: &Path, is_dir: bool) {
    use std::os::windows::process::CommandExt;
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(dom), Ok(u)) if !dom.trim().is_empty() && !u.trim().is_empty() => {
            format!("{}\\{}", dom.trim(), u.trim())
        }
        (_, Ok(u)) if !u.trim().is_empty() => u.trim().to_string(),
        _ => return,
    };
    let grant = if is_dir {
        format!("{user}:(OI)(CI)F")
    } else {
        format!("{user}:F")
    };
    let _ = std::process::Command::new("icacls")
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(grant)
        .creation_flags(0x0800_0000)
        .output();
}

#[cfg(not(windows))]
fn restrict_permissions(path: &Path, is_dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if is_dir { 0o700 } else { 0o600 };
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_default_path_under_localappdata_aristabot_and_respects_override() {
        let p_override = collective_keys_path_from_env(
            Some(r"D:\custom\my-keys.json"),
            Some(r"C:\Users\demo\AppData\Local"),
            Some(r"C:\Users\demo"),
        );
        assert_eq!(p_override, PathBuf::from(r"D:\custom\my-keys.json"));

        let p_local = collective_keys_path_from_env(
            None,
            Some(r"C:\Users\demo\AppData\Local"),
            Some(r"C:\Users\demo"),
        );
        assert_eq!(
            p_local,
            PathBuf::from(r"C:\Users\demo\AppData\Local")
                .join("AristaBot")
                .join("collective-keys.json")
        );

        let p_home = collective_keys_path_from_env(None, Some("   "), Some(r"C:\Users\demo"));
        assert_eq!(
            p_home,
            PathBuf::from(r"C:\Users\demo")
                .join("AppData")
                .join("Local")
                .join("AristaBot")
                .join("collective-keys.json")
        );
    }
}
