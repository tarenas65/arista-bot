//! Per-server collectives (local key isolation), configurable instance rally roles
//! (Scout / Setter / Joiner / Disabled), shared boss queue, High-Tier Alliance Mode (1-troop setter),
//! and an optional local-credential external coordinate input interface (e.g. future iScout API).
//!
//! Safety guarantees:
//! - Collective keys and external credentials NEVER leave the local PC.
//! - Strict isolation: a boss or rally from server/collective A can NEVER leak to server/collective B.
//! - Only verified PvE bosses/monsters from `i18n::ALL_BOSSES` are accepted (never players/cities).

use crate::i18n::{self, OcrToken};
use crate::models::{
    default_boss_catalog, default_entity_catalog, AccountConfig, BossCatalogEntry, BossCategory,
    BossListKind, InstanceBossSelection, InstanceRole, MapEntityCatalogEntry,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Filters applied by a collective's visual scout and external coordinate ingestion.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScoutFilters {
    /// Allowed canonical boss names (empty = all known PvE bosses in `ALL_BOSSES`).
    pub jefes_permitidos: Vec<String>,
    /// Minimum boss tier/level (inclusive).
    pub nivel_min: u8,
    /// Maximum boss tier/level (inclusive).
    pub nivel_max: u8,
    /// Maximum distance in tiles from collective hive (0 = unlimited).
    pub distancia_max: i32,
    /// Optional hive coordinates for distance checks.
    pub hive_x: Option<i32>,
    pub hive_y: Option<i32>,
    /// Minimum stamina required before scouting/setting.
    pub stamina_min: u32,
    /// Queue entry TTL in seconds (default 5 min).
    pub ttl_segundos: i64,
}

impl Default for ScoutFilters {
    fn default() -> Self {
        Self {
            jefes_permitidos: Vec::new(),
            nivel_min: 1,
            nivel_max: 25,
            distancia_max: 150,
            hive_x: None,
            hive_y: None,
            stamina_min: 100,
            ttl_segundos: 1800,
        }
    }
}

/// Normal-mode rally setter settings (Option B: uses instance's own troops preset).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SetterConfig {
    pub preset_normal: u8,
    pub nivel_min: u8,
    pub nivel_max: u8,
    pub rally_minutos: u16, // 5 | 10 | 30 | 60
    pub stamina_min: u32,
}

impl Default for SetterConfig {
    fn default() -> Self {
        Self {
            preset_normal: 1,
            nivel_min: 1,
            nivel_max: 17,
            rally_minutos: 5,
            stamina_min: 100,
        }
    }
}

/// A single manual priority rule (reorderable up/down in the panel).
/// Can match an exact (boss_type + tier), a boss_type (any tier), or a tier (any boss).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PriorityRule {
    pub boss_type: Option<String>,
    pub tier: Option<u8>,
    pub etiqueta: String,
}

impl Default for PriorityRule {
    fn default() -> Self {
        Self {
            boss_type: None,
            tier: None,
            etiqueta: String::new(),
        }
    }
}

impl PriorityRule {
    pub fn matches(&self, boss_type: &str, tier: u8) -> bool {
        let boss_ok = match self.boss_type.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(b) => b.eq_ignore_ascii_case(boss_type),
            None => true,
        };
        let tier_ok = match self.tier {
            Some(t) => t == tier,
            None => true,
        };
        (self.boss_type.as_deref().is_some_and(|s| !s.trim().is_empty()) || self.tier.is_some())
            && boss_ok
            && tier_ok
    }

    pub fn display_label(&self) -> String {
        if !self.etiqueta.trim().is_empty() {
            return self.etiqueta.trim().to_string();
        }
        match (
            self.boss_type.as_deref().filter(|s| !s.trim().is_empty()),
            self.tier,
        ) {
            (Some(b), Some(t)) => format!("{b} Lv{t}"),
            (Some(b), None) => b.to_string(),
            (None, Some(t)) => format!("Nivel {t}"),
            (None, None) => "Regla".into(),
        }
    }
}

/// Visual boss selection and manual priority ordering per collective.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BossSelectionConfig {
    /// When true, ONLY bosses listed in `jefes_activos` are allowed (unchecked bosses are blocked).
    pub seleccion_personalizada: bool,
    /// Checked canonical boss names from `i18n::ALL_BOSSES`.
    pub jefes_activos: Vec<String>,
    /// Checked boss tiers/levels (1..=25). Empty = fall back to `filtros.nivel_min..=nivel_max`.
    pub niveles_activos: Vec<u8>,
    /// Reorderable priority rules evaluated BEFORE default descending-level sorting.
    pub prioridad_manual: Vec<PriorityRule>,
}

impl Default for BossSelectionConfig {
    fn default() -> Self {
        Self {
            seleccion_personalizada: false,
            jefes_activos: i18n::ALL_BOSSES.iter().map(|(c, _)| (*c).to_string()).collect(),
            niveles_activos: (1..=21).collect(),
            prioridad_manual: Vec::new(),
        }
    }
}

/// High-tier alliance mode (Option A, e.g. tiers 18-21): starts rally with 1 T1 soldier +
/// Nathan Green (Nathanael Greene) so alliance members contribute heavy troops.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HighTierModeConfig {
    pub activo: bool,
    pub nivel_min: u8,
    pub nivel_max: u8,
    pub setter_una_tropa: bool,
    pub general_t1: String,
    pub setter_preset_una_tropa: u8,
    pub rally_minutos: u16,
    pub permitir_granjas_una_tropa: bool,
    /// Estimated alliance power contribution in Millions (0 = unknown/unconfirmed).
    pub alianza_poder_estimado_m: f64,
    /// Explicit confirmation by Tomas to allow live T1 rallies even when alliance power is unconfirmed.
    pub confirmar_t1_alianza: bool,
}

impl Default for HighTierModeConfig {
    fn default() -> Self {
        Self {
            activo: true,
            nivel_min: 18,
            nivel_max: 21,
            setter_una_tropa: true,
            general_t1: "Nathan Green".into(),
            setter_preset_una_tropa: 8,
            rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
            permitir_granjas_una_tropa: true,
            alianza_poder_estimado_m: 0.0,
            confirmar_t1_alianza: false,
        }
    }
}

/// Collective-level joiner defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JoinerCollectiveConfig {
    pub usar_preset_una_tropa: bool,
    pub prioridad_sondeo_seg: u64,
}

impl Default for JoinerCollectiveConfig {
    fn default() -> Self {
        Self {
            usar_preset_una_tropa: true,
            prioridad_sondeo_seg: 25,
        }
    }
}

/// Optional future external API input (e.g. official iScout API with local-only credentials).
/// No scraping, no reverse-engineered protocols, no cloud credential sharing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IScoutSourceConfig {
    pub enabled: bool,
    pub api_base_url: String,
    /// Path to a local file holding API credentials (never transmitted to third parties).
    pub local_credentials_path: Option<String>,
}

impl Default for IScoutSourceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_base_url: String::new(),
            local_credentials_path: None,
        }
    }
}

/// A per-server collective with its own local key, visual boss selection, reorderable priority,
/// adaptive power safety margin, setter/high-tier rules, and queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectiveConfig {
    pub id: String,
    pub nombre: String,
    pub server_id: String,
    /// Local-only key required by every member instance of this collective (never leaves PC).
    pub key: String,
    /// Fingerprint of (server_id + boss selection) at the moment the key was generated.
    pub key_fingerprint: String,
    pub activo: bool,
    pub parada_emergencia: bool,
    /// Safety margin percentage required over estimated boss power (default 15%).
    pub margen_seguridad_pct: f64,
    /// Optional per-collective boss power overrides in Millions (keys: "ymir:5" or "tier:18").
    pub poder_jefes_m: HashMap<String, f64>,
    pub seleccion_jefes: BossSelectionConfig,
    pub filtros: ScoutFilters,
    pub setter: SetterConfig,
    pub high_tier: HighTierModeConfig,
    pub joiner: JoinerCollectiveConfig,
    pub iscout: IScoutSourceConfig,
}

impl CollectiveConfig {
    /// Enforce safety invariants (both normal and high-tier rallies strictly 5 minutes).
    pub fn sanitize(&mut self) {
        self.setter.rally_minutos = crate::models::ENFORCED_RALLY_MINUTES;
        self.high_tier.rally_minutos = crate::models::ENFORCED_RALLY_MINUTES;
    }
}

impl Default for CollectiveConfig {
    fn default() -> Self {
        Self {
            id: "colectivo_1".into(),
            nombre: "Colectivo Principal".into(),
            server_id: String::new(),
            key: String::new(),
            key_fingerprint: String::new(),
            activo: true,
            parada_emergencia: false,
            margen_seguridad_pct: 15.0,
            poder_jefes_m: HashMap::new(),
            seleccion_jefes: BossSelectionConfig::default(),
            filtros: ScoutFilters::default(),
            setter: SetterConfig::default(),
            high_tier: HighTierModeConfig::default(),
            joiner: JoinerCollectiveConfig::default(),
            iscout: IScoutSourceConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PowerVerdict {
    SafeToKill,
    InsufficientPower,
    UncertainAlliancePower,
    ModeNotEnabled,
    BossNotAllowedForInstance,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerAssessment {
    pub verdict: PowerVerdict,
    pub boss_power_m: f64,
    pub required_power_m: f64,
    pub available_power_m: f64,
    pub plan: Option<RallyDispatchPlan>,
    pub motivo: String,
}

/// Deterministic 8-hex fingerprint of (server_id + selected boss types + selected levels).
/// Used to detect when server or boss selection changed and the local collective key should be regenerated.
pub fn compute_config_fingerprint(col: &CollectiveConfig) -> String {
    let mut bosses = col.seleccion_jefes.jefes_activos.clone();
    bosses.sort();
    bosses.dedup();
    let mut levels = col.seleccion_jefes.niveles_activos.clone();
    levels.sort_unstable();
    levels.dedup();
    let raw = format!(
        "srv={}|custom={}|bosses={}|lvls={:?}|fmin={}|fmax={}",
        col.server_id.trim().to_ascii_lowercase(),
        col.seleccion_jefes.seleccion_personalizada,
        bosses.join(","),
        levels,
        col.filtros.nivel_min,
        col.filtros.nivel_max,
    );
    // 64-bit FNV-1a
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in raw.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08X}", (h ^ (h >> 32)) as u32)
}

pub fn is_key_stale(col: &CollectiveConfig) -> bool {
    !col.key.trim().is_empty()
        && !col.key_fingerprint.trim().is_empty()
        && col.key_fingerprint != compute_config_fingerprint(col)
}

#[cfg(windows)]
fn fill_os_random(buf: &mut [u8]) {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    // SAFETY: `buf` is valid writable memory for `buf.len()` bytes.
    let rc = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if rc != 0 {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x517cc1b727220a95);
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (seed.rotate_left((i * 7) as u32) ^ (i as u64 * 0x9e)) as u8;
        }
    }
}

#[cfg(not(windows))]
fn fill_os_random(buf: &mut [u8]) {
    use std::io::Read;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(buf);
    }
}

/// Generate a unique ESB-style local collective key bound to server + boss-selection fingerprint + OS CSPRNG.
/// The key stays strictly local on this PC.
pub fn generate_collective_key(col: &CollectiveConfig) -> (String, String) {
    let fp = compute_config_fingerprint(col);
    let srv: String = col
        .server_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    let srv_tag = if srv.is_empty() { "SRV".to_string() } else { srv };
    let mut rnd = [0u8; 10];
    fill_os_random(&mut rnd);
    let hex: String = rnd.iter().map(|b| format!("{b:02X}")).collect();
    let key = format!("ESB-{srv_tag}-{}-{}-{}", &fp[..4], &hex[0..8], &hex[8..20]);
    (key, fp)
}

/// Parse Viking difficulty from OCR/user text: "facil" (fácil/easy/suave), "normal" (medio/medium), "dificil" (difícil/hard).
pub fn parse_viking_difficulty(text: &str) -> Option<&'static str> {
    let low = i18n::normalize(text);
    if low.contains("hard") || low.contains("dificil") {
        return Some("dificil");
    }
    if low.contains("medio") || low.contains("medium") || low.contains("normal") {
        return Some("normal");
    }
    if low.contains("suave") || low.contains("facil") || low.contains("easy") {
        return Some("facil");
    }
    None
}

fn viking_diff_aliases(canonical: &str) -> &'static [&'static str] {
    match canonical {
        "facil" | "suave" => &["facil", "suave", "easy"],
        "normal" | "medio" => &["normal", "medio", "medium"],
        "dificil" | "hard" => &["dificil", "hard"],
        _ => &[],
    }
}

fn viking_diff_label_es(canonical: &str) -> &'static str {
    match canonical {
        "facil" | "suave" => "Fácil",
        "normal" | "medio" => "Normal",
        "dificil" | "hard" => "Difícil",
        _ => "Normal",
    }
}

/// Resolve a boss name or alias against the editable boss catalog (falls back to `i18n::canonical_boss`).
pub fn resolve_catalog_boss<'a>(
    raw: &str,
    catalog: &'a [BossCatalogEntry],
) -> Option<&'a BossCatalogEntry> {
    let low = i18n::normalize(raw);
    if matches!(low.as_str(), "hydra_medium" | "hydra_legendary") {
        if let Some(entry) = catalog.iter().find(|e| e.id.eq_ignore_ascii_case("hydra")) {
            return Some(entry);
        }
    }
    if let Some(canon) = sanitize_pve_boss(raw) {
        if let Some(entry) = catalog.iter().find(|e| e.id.eq_ignore_ascii_case(canon)) {
            return Some(entry);
        }
    }
    // Check direct id or custom catalog aliases
    for entry in catalog {
        if low == entry.id.to_ascii_lowercase()
            || low == i18n::normalize(&entry.nombre_es)
            || entry.aliases.iter().any(|a| {
                let na = i18n::normalize(a);
                !na.is_empty() && low.contains(&na)
            })
        {
            return Some(entry);
        }
    }
    None
}

fn format_levels_compact(lvls: &[u8]) -> String {
    if lvls.is_empty() {
        return String::new();
    }
    let mut s = lvls.to_vec();
    s.sort_unstable();
    s.dedup();
    if s.len() > 2 && s.last().copied().unwrap_or(0) - s[0] + 1 == s.len() as u8 {
        format!("{}-{}", s[0], s[s.len() - 1])
    } else {
        s.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")
    }
}

pub fn format_boss_tier_or_variant(entry: Option<&BossCatalogEntry>, tier: u8) -> String {
    if let Some(lbl) = entry.and_then(|e| e.variant_label(tier)) {
        format!("({lbl})")
    } else {
        format!("Nv.{tier}")
    }
}

pub fn format_levels_or_variants_compact(entry: Option<&BossCatalogEntry>, lvls: &[u8]) -> String {
    if let Some(e) = entry {
        if e.has_named_variants() {
            let mut s = lvls.to_vec();
            s.sort_unstable();
            s.dedup();
            let names: Vec<String> = s
                .into_iter()
                .map(|n| {
                    e.variant_label(n)
                        .map(String::from)
                        .unwrap_or_else(|| format!("Nv.{n}"))
                })
                .collect();
            return names.join(", ");
        }
    }
    format_levels_compact(lvls)
}

/// Validates whether a specific instance/account allows a boss+tier(+optional Viking difficulty)
/// in the given list (`BossListKind::Unirse` for Lista A joiner, `BossListKind::Autosetter` for Lista B scout/setter).
pub fn check_instance_boss_allowed_for_list(
    acc: &AccountConfig,
    col: &CollectiveConfig,
    catalog: &[BossCatalogEntry],
    list_kind: BossListKind,
    raw_boss: &str,
    tier: u8,
    difficulty: Option<&str>,
) -> Result<(), String> {
    let list_tag = match list_kind {
        BossListKind::Unirse => "[Lista Unirse]",
        BossListKind::Autosetter => "[Lista Matar en rallies]",
    };
    let cat_entry = resolve_catalog_boss(raw_boss, catalog);
    let canon = cat_entry
        .map(|e| e.id.as_str())
        .or_else(|| sanitize_pve_boss(raw_boss))
        .ok_or_else(|| format!("{list_tag} Objetivo '{raw_boss}' rechazado: solo se permiten jefes PvE"))?;
    let display_name = cat_entry.map(|e| e.nombre_es.as_str()).unwrap_or(canon);

    let sel = acc.boss_selection_for(list_kind);

    // If instance did NOT set a custom per-account selection for this list, inherit collective selection cleanly.
    if !sel.personalizada {
        return is_boss_selected(col, canon, tier);
    }

    // Generic "pan" without troop variant: match any active Pan variant rule that accepts `tier`.
    if canon.eq_ignore_ascii_case("pan") && !sel.reglas.contains_key("pan") {
        let pan_variants = ["pan_ranged", "pan_ground", "pan_mounted"];
        let mut last_err = None;
        for vid in pan_variants {
            if let Some(r) = sel.reglas.get(vid) {
                if r.activo {
                    match check_instance_boss_allowed_for_list(acc, col, catalog, list_kind, vid, tier, difficulty) {
                        Ok(()) => return Ok(()),
                        Err(e) => last_err = Some(e),
                    }
                }
            }
        }
        return Err(last_err.unwrap_or_else(|| {
            format!(
                "{list_tag} Ninguna variante de Pan (Distancia/Tierra/Montada) está marcada para '{}'",
                acc.nombre
            )
        }));
    }

    let Some(rule) = sel
        .reglas
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(canon))
        .map(|(_, v)| v)
    else {
        return Err(format!(
            "{list_tag} Jefe '{display_name}' no está marcado para la instancia '{}'",
            acc.nombre
        ));
    };

    if !rule.activo {
        return Err(format!(
            "{list_tag} Jefe '{display_name}' desmarcado en la instancia '{}'",
            acc.nombre
        ));
    }

    // Fixed-tier Normal Map Bosses B1..B23 (Zombie 1 .. Garmr 23): being checked allows its tier
    if let Some(fixed) = cat_entry.and_then(|e| e.nivel_fijo) {
        if tier > 0 && tier != fixed {
            return Err(format!(
                "{list_tag} {display_name} es nivel fijo B{fixed} (recibido Nv.{tier}) en '{}'",
                acc.nombre
            ));
        }
        return Ok(());
    }

    let catalog_cap = cat_entry.map(|e| e.max_nivel).unwrap_or(50).max(1);
    let is_viking = canon.eq_ignore_ascii_case("viking")
        || cat_entry.is_some_and(|e| e.tiene_dificultad);

    if is_viking && !rule.dificultades.is_empty() {
        let check_diff_rule = |diff_key: &str, drule: &crate::models::VikingDifficultyRule| -> Result<(), String> {
            let dlbl = viking_diff_label_es(diff_key);
            if !drule.activo {
                return Err(format!(
                    "{list_tag} Vikingo dificultad '{dlbl}' desmarcada en '{}'",
                    acc.nombre
                ));
            }
            if !drule.niveles_activos.is_empty() {
                if !drule.niveles_activos.contains(&tier) || tier > catalog_cap {
                    return Err(format!(
                        "{list_tag} Vikingo ({dlbl}) Nv.{tier} no está marcado en '{}' (marcados: {})",
                        acc.nombre,
                        format_levels_compact(&drule.niveles_activos)
                    ));
                }
            } else {
                let dmin = drule.nivel_min.max(1);
                let dmax = drule.nivel_max.min(catalog_cap).max(dmin);
                if tier < dmin || tier > dmax {
                    return Err(format!(
                        "{list_tag} Vikingo ({dlbl}) Nv.{tier} fuera del rango permitido (Nv.{dmin}..Nv.{dmax}) en '{}'",
                        acc.nombre
                    ));
                }
            }
            if drule.poder_min_m > 0 || drule.poder_max_m > 0 {
                let est_m = estimated_boss_power_with_diff_m(col, "viking", tier, Some(diff_key));
                if drule.poder_min_m > 0 && est_m < drule.poder_min_m as f64 {
                    return Err(format!(
                        "{list_tag} Vikingo ({dlbl}) Nv.{tier} (~{est_m:.1}M) por debajo del poder mínimo ({}M) en '{}'",
                        drule.poder_min_m, acc.nombre
                    ));
                }
                if drule.poder_max_m > 0 && est_m > drule.poder_max_m as f64 {
                    return Err(format!(
                        "{list_tag} Vikingo ({dlbl}) Nv.{tier} (~{est_m:.1}M) supera el poder máximo ({}M) en '{}'",
                        drule.poder_max_m, acc.nombre
                    ));
                }
            }
            Ok(())
        };

        if let Some(diff_raw) = difficulty {
            let diff = parse_viking_difficulty(diff_raw).unwrap_or(diff_raw);
            let aliases = viking_diff_aliases(diff);
            let Some(drule) = rule
                .dificultades
                .iter()
                .find(|(k, _)| {
                    k.eq_ignore_ascii_case(diff)
                        || aliases.iter().any(|al| k.eq_ignore_ascii_case(al))
                })
                .map(|(_, v)| v)
            else {
                return Err(format!(
                    "{list_tag} Vikingo dificultad '{}' no está activada en '{}'",
                    viking_diff_label_es(diff),
                    acc.nombre
                ));
            };
            return check_diff_rule(diff, drule);
        } else {
            let any_ok = rule
                .dificultades
                .iter()
                .any(|(k, d)| check_diff_rule(k, d).is_ok());
            if !any_ok {
                return Err(format!(
                    "{list_tag} Vikingo Nv.{tier} no encaja en ninguna dificultad/poder activo de '{}'",
                    acc.nombre
                ));
            }
            return Ok(());
        }
    }

    if !rule.niveles_activos.is_empty() {
        if tier == 0 || tier > catalog_cap || !rule.niveles_activos.contains(&tier) {
            let tier_lbl = format_boss_tier_or_variant(cat_entry, tier);
            let marked_lbl = format_levels_or_variants_compact(cat_entry, &rule.niveles_activos);
            let kind_lbl = if cat_entry.is_some_and(|e| e.has_named_variants()) {
                "variantes marcadas"
            } else {
                "niveles marcados"
            };
            return Err(format!(
                "{list_tag} {display_name} {tier_lbl} NO está marcado en '{}' ({kind_lbl}: {marked_lbl})",
                acc.nombre,
            ));
        }
        return Ok(());
    }

    let min_lv = rule.nivel_min.max(1);
    let max_lv = rule.nivel_max.min(catalog_cap).max(min_lv);
    if tier < min_lv {
        let tier_lbl = format_boss_tier_or_variant(cat_entry, tier);
        let min_lbl = format_boss_tier_or_variant(cat_entry, min_lv);
        return Err(format!(
            "{list_tag} {display_name} {tier_lbl} por debajo del mínimo permitido ({min_lbl}) en '{}'",
            acc.nombre
        ));
    }
    if tier > max_lv {
        let tier_lbl = format_boss_tier_or_variant(cat_entry, tier);
        let max_lbl = format_boss_tier_or_variant(cat_entry, max_lv);
        return Err(format!(
            "{list_tag} {display_name} {tier_lbl} supera el máximo permitido ({max_lbl}) en '{}'",
            acc.nombre
        ));
    }
    Ok(())
}

/// Convenience wrapper defaulting to Lista B (`Autosetter`).
pub fn check_instance_boss_allowed(
    acc: &AccountConfig,
    col: &CollectiveConfig,
    catalog: &[BossCatalogEntry],
    raw_boss: &str,
    tier: u8,
    difficulty: Option<&str>,
) -> Result<(), String> {
    check_instance_boss_allowed_for_list(
        acc,
        col,
        catalog,
        BossListKind::Autosetter,
        raw_boss,
        tier,
        difficulty,
    )
}

/// Counts `(active_bosses, active_levels)` in a single `InstanceBossSelection` against the catalog.
pub fn count_boss_selection_stats(
    sel: &InstanceBossSelection,
    catalog: &[BossCatalogEntry],
) -> (usize, usize) {
    if !sel.personalizada {
        return (0, 0);
    }
    let mut bosses = 0usize;
    let mut levels = 0usize;
    for entry in catalog {
        let Some(rule) = sel
            .reglas
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&entry.id))
            .map(|(_, v)| v)
        else {
            continue;
        };
        if !rule.activo {
            continue;
        }
        let cap = entry.max_nivel.max(1);
        if entry.tiene_dificultad && !rule.dificultades.is_empty() {
            let mut vik_lvls = 0usize;
            for canon_k in ["facil", "normal", "dificil"] {
                let aliases = viking_diff_aliases(canon_k);
                if let Some((_, d)) = rule
                    .dificultades
                    .iter()
                    .find(|(k, _)| aliases.iter().any(|al| k.eq_ignore_ascii_case(al)))
                {
                    if d.activo {
                        if !d.niveles_activos.is_empty() {
                            let mut uniq: Vec<u8> = d
                                .niveles_activos
                                .iter()
                                .copied()
                                .filter(|&n| n >= 1 && n <= cap)
                                .collect();
                            uniq.sort_unstable();
                            uniq.dedup();
                            vik_lvls += uniq.len();
                        } else {
                            let lo = d.nivel_min.max(1).min(cap);
                            let hi = d.nivel_max.min(cap).max(lo);
                            vik_lvls += usize::from(hi - lo + 1);
                        }
                    }
                }
            }
            if vik_lvls > 0 {
                bosses += 1;
                levels += vik_lvls;
            }
        } else if entry.nivel_fijo.is_some() {
            bosses += 1;
            levels += 1;
        } else if !rule.niveles_activos.is_empty() {
            let mut uniq: Vec<u8> = rule
                .niveles_activos
                .iter()
                .copied()
                .filter(|&n| n >= 1 && n <= cap)
                .collect();
            uniq.sort_unstable();
            uniq.dedup();
            if !uniq.is_empty() {
                bosses += 1;
                levels += uniq.len();
            }
        } else {
            let lo = rule.nivel_min.max(1).min(cap);
            let hi = rule.nivel_max.min(cap).max(lo);
            bosses += 1;
            levels += usize::from(hi - lo + 1);
        }
    }
    (bosses, levels)
}

/// Counts marked entities in the «Buscador de entidades» tab of a single `InstanceBossSelection`.
pub fn count_entity_selection_stats(
    sel: &InstanceBossSelection,
    entities: &[MapEntityCatalogEntry],
) -> usize {
    if sel.entidades.is_empty() {
        return 0;
    }
    if entities.is_empty() {
        return sel.entidades.values().filter(|&&v| v).count();
    }
    entities
        .iter()
        .filter(|e| {
            sel.entidades
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&e.id))
                .is_some_and(|(_, &v)| v)
        })
        .count()
}

/// Human-readable Spanish summary of a single `InstanceBossSelection`.
pub fn summarize_boss_selection_es(
    sel: &InstanceBossSelection,
    catalog: &[BossCatalogEntry],
) -> String {
    if !sel.personalizada {
        return "Hereda colectivo".into();
    }
    let mut rot = Vec::new();
    let mut quin = Vec::new();
    let mut fds = Vec::new();
    let mut temp = Vec::new();
    let mut vik = Vec::new();
    let mut norm = Vec::new();

    for entry in catalog {
        let Some(rule) = sel
            .reglas
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&entry.id))
            .map(|(_, v)| v)
        else {
            continue;
        };
        if !rule.activo {
            continue;
        }
        if entry.tiene_dificultad && !rule.dificultades.is_empty() {
            let mut dparts = Vec::new();
            for (canon_k, lbl) in [("facil", "Fácil"), ("normal", "Normal"), ("dificil", "Difícil")] {
                let aliases = viking_diff_aliases(canon_k);
                if let Some((_, d)) = rule
                    .dificultades
                    .iter()
                    .find(|(k, _)| aliases.iter().any(|al| k.eq_ignore_ascii_case(al)))
                {
                    if d.activo {
                        let lv_txt = if !d.niveles_activos.is_empty() {
                            format!("[{}]", format_levels_compact(&d.niveles_activos))
                        } else {
                            format!("{}-{}", d.nivel_min.max(1), d.nivel_max.min(entry.max_nivel))
                        };
                        let pwr_txt = if d.poder_min_m > 0 || d.poder_max_m > 0 {
                            format!(
                                " {}–{}M",
                                d.poder_min_m,
                                if d.poder_max_m > 0 {
                                    d.poder_max_m.to_string()
                                } else {
                                    "∞".into()
                                }
                            )
                        } else {
                            String::new()
                        };
                        dparts.push(format!("{lbl} {lv_txt}{pwr_txt}"));
                    }
                }
            }
            if !dparts.is_empty() {
                vik.push(format!("Vikingo ({})", dparts.join(", ")));
            }
        } else if entry.nivel_fijo.is_some() {
            norm.push(entry.nombre_es.clone());
        } else {
            let item = if !rule.niveles_activos.is_empty() {
                format!(
                    "{} [{}]",
                    entry.nombre_es,
                    format_levels_or_variants_compact(Some(entry), &rule.niveles_activos)
                )
            } else {
                let max_lv = rule.nivel_max.min(entry.max_nivel).max(1);
                if rule.nivel_min > 1 {
                    format!("{} {}-{max_lv}", entry.nombre_es, rule.nivel_min)
                } else {
                    format!("{} ≤{max_lv}", entry.nombre_es)
                }
            };
            match entry.categoria {
                BossCategory::EventoRotativo => rot.push(item),
                BossCategory::Quincenal => quin.push(item),
                BossCategory::FinSemana => fds.push(item),
                BossCategory::TemporadaEspecial => temp.push(item),
                BossCategory::Vikingo => vik.push(item),
                BossCategory::NormalMapa => norm.push(item),
            }
        }
    }

    let ent_catalog = default_entity_catalog();
    let mut active_entities: Vec<String> = Vec::new();
    for ent in &ent_catalog {
        if sel
            .entidades
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&ent.id))
            .is_some_and(|(_, &v)| v)
        {
            active_entities.push(ent.nombre_es.clone());
        }
    }
    for (k, &v) in &sel.entidades {
        if v && !ent_catalog.iter().any(|e| e.id.eq_ignore_ascii_case(k)) {
            active_entities.push(k.clone());
        }
    }

    let total = rot.len() + quin.len() + fds.len() + temp.len() + vik.len() + norm.len();
    if total == 0 && active_entities.is_empty() {
        return "Ningún jefe ni entidad marcada".into();
    }

    let fmt_grp = |lbl: &str, list: &[String], lim: usize| -> Option<String> {
        if list.is_empty() {
            return None;
        }
        let preview = if list.len() <= lim {
            list.join(", ")
        } else {
            format!("{}, +{} más", list[..lim].join(", "), list.len() - lim)
        };
        Some(format!("{lbl} ({}): {preview}", list.len()))
    };

    let mut sections = Vec::new();
    if let Some(s) = fmt_grp("Rotativos", &rot, 3) { sections.push(s); }
    if let Some(s) = fmt_grp("Quincenales", &quin, 3) { sections.push(s); }
    if let Some(s) = fmt_grp("Fin de semana", &fds, 2) { sections.push(s); }
    if let Some(s) = fmt_grp("Eventos", &temp, 2) { sections.push(s); }
    if !vik.is_empty() { sections.push(vik.join(", ")); }
    if let Some(s) = fmt_grp("Normales", &norm, 3) { sections.push(s); }
    if let Some(s) = fmt_grp("Entidades", &active_entities, 3) { sections.push(s); }
    sections.join(" · ")
}

/// Human-readable Spanish summary of ONE specific boss list (`Unirse` or `Autosetter`) for an account.
pub fn summarize_instance_boss_list_es(
    acc: &AccountConfig,
    catalog: &[BossCatalogEntry],
    list_kind: BossListKind,
) -> String {
    summarize_boss_selection_es(acc.boss_selection_for(list_kind), catalog)
}

/// Combined Spanish summary displaying BOTH independent lists (Unirse + Matar en rallies) for an account.
pub fn summarize_instance_boss_selection_es(
    acc: &AccountConfig,
    catalog: &[BossCatalogEntry],
) -> String {
    let u = summarize_instance_boss_list_es(acc, catalog, BossListKind::Unirse);
    let s = summarize_instance_boss_list_es(acc, catalog, BossListKind::Autosetter);
    if u == s {
        format!("Unirse y Matar en rallies: {u}")
    } else {
        format!("Unirse: {u} | Matar en rallies: {s}")
    }
}

/// Checks whether a canonical PvE boss & tier is currently checked in this collective's visual selection.
pub fn is_boss_selected(col: &CollectiveConfig, canon_boss: &str, tier: u8) -> Result<(), String> {
    let sel = &col.seleccion_jefes;
    if sel.seleccion_personalizada {
        if sel.jefes_activos.is_empty()
            || !sel
                .jefes_activos
                .iter()
                .any(|b| b.eq_ignore_ascii_case(canon_boss))
        {
            return Err(format!(
                "Jefe '{canon_boss}' no está marcado en la selección del colectivo '{}'",
                col.id
            ));
        }
    } else if !col.filtros.jefes_permitidos.is_empty()
        && !col.filtros.jefes_permitidos.iter().any(|allowed| {
            allowed.eq_ignore_ascii_case("todos") || allowed.eq_ignore_ascii_case(canon_boss)
        })
    {
        return Err(format!(
            "Jefe '{canon_boss}' excluido por filtros del colectivo '{}'",
            col.id
        ));
    }

    if !sel.niveles_activos.is_empty() {
        if !sel.niveles_activos.contains(&tier) {
            return Err(format!(
                "Nivel Lv{tier} no está marcado en la selección del colectivo '{}'",
                col.id
            ));
        }
    } else if tier < col.filtros.nivel_min || tier > col.filtros.nivel_max {
        return Err(format!(
            "Rango Lv{tier} fuera del filtro del colectivo ({}..={})",
            col.filtros.nivel_min, col.filtros.nivel_max
        ));
    }
    Ok(())
}

/// Human-readable Spanish summary of the collective's active boss selection and priority order.
pub fn summarize_selection_es(col: &CollectiveConfig) -> String {
    let sel = &col.seleccion_jefes;
    let total_known = i18n::ALL_BOSSES.len();
    let boss_part = if !sel.seleccion_personalizada {
        format!("Todos los jefes PvE ({total_known})")
    } else if sel.jefes_activos.is_empty() {
        "0 jefes marcados (ninguno activo)".into()
    } else if sel.jefes_activos.len() >= total_known {
        format!("Todos los jefes ({})", sel.jefes_activos.len())
    } else {
        format!("{} tipos ({})", sel.jefes_activos.len(), sel.jefes_activos.join(", "))
    };
    let lvl_part = if sel.niveles_activos.is_empty() {
        format!("Lv{}-{}", col.filtros.nivel_min, col.filtros.nivel_max)
    } else {
        let mut lv = sel.niveles_activos.clone();
        lv.sort_unstable();
        lv.dedup();
        if lv.len() <= 8 {
            format!("Niveles: {}", lv.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", "))
        } else {
            format!("{} niveles ({}..{})", lv.len(), lv[0], lv[lv.len() - 1])
        }
    };
    let prio_part = if sel.prioridad_manual.is_empty() {
        "Prioridad: mayor a menor nivel (cercanía / antigüedad en empate)".into()
    } else {
        let labels: Vec<String> = sel.prioridad_manual.iter().map(|r| r.display_label()).collect();
        format!("Prioridad manual: {} > resto mayor a menor nivel", labels.join(" > "))
    };
    format!("{boss_part} · {lvl_part} · {prio_part}")
}

/// Priority sort key (lower sorts FIRST):
/// 1. Manual priority rule index (`0..N`, or `usize::MAX` if no manual rule matches)
/// 2. Higher boss tier/level first (`Reverse(tier)`)
/// 3. Closest distance to collective hive (if hive coords configured; else 0)
/// 4. Oldest detection timestamp (`detected_at` ascending)
pub fn boss_priority_key(col: &CollectiveConfig, boss: &QueuedBoss) -> (usize, std::cmp::Reverse<u8>, i64, i64) {
    let manual_idx = col
        .seleccion_jefes
        .prioridad_manual
        .iter()
        .position(|r| r.matches(&boss.boss_type, boss.tier))
        .unwrap_or(usize::MAX);
    let dist_sq = match (col.filtros.hive_x, col.filtros.hive_y) {
        (Some(hx), Some(hy)) => {
            let dx = i64::from(boss.x - hx);
            let dy = i64::from(boss.y - hy);
            dx * dx + dy * dy
        }
        _ => 0,
    };
    (manual_idx, std::cmp::Reverse(boss.tier), dist_sq, boss.detected_at)
}

/// Estimate required boss power in Millions (M) with per-collective overrides support.
pub fn estimated_boss_power_m(col: &CollectiveConfig, boss_type: &str, tier: u8) -> f64 {
    let exact_key = format!("{}:{}", boss_type.to_ascii_lowercase(), tier);
    if let Some(&v) = col.poder_jefes_m.get(&exact_key) {
        if v > 0.0 {
            return v;
        }
    }
    if matches!(boss_type, "pan_ranged" | "pan_ground" | "pan_mounted") {
        return estimated_boss_power_m(col, "pan", tier);
    }
    let tier_key = format!("tier:{tier}");
    if let Some(&v) = col.poder_jefes_m.get(&tier_key) {
        if v > 0.0 {
            return v;
        }
    }
    // Calibrated baseline power table in Millions (M) by tier 1..=25
    let base: f64 = match tier {
        0 | 1 => 0.6,
        2 => 1.5,
        3 => 3.5,
        4 => 6.0,
        5 => 10.0,
        6 => 18.0,
        7 => 32.0,
        8 => 50.0,
        9 => 75.0,
        10 => 105.0,
        11 => 145.0,
        12 => 195.0,
        13 => 260.0,
        14 => 340.0,
        15 => 450.0,
        16 => 600.0,
        17 => 780.0,
        18 => 1000.0,
        19 => 1350.0,
        20 => 1800.0,
        21 => 2400.0,
        22 => 3100.0,
        23 => 4000.0,
        24 => 5000.0,
        _ => 6500.0,
    };
    let mult: f64 = match boss_type.to_ascii_lowercase().as_str() {
        "ymir" | "hydra" | "pan" => 1.15,
        "cerberus" | "bayard" | "typhon" => 1.10,
        "viking" | "golem" | "baphomet" => 1.05,
        _ => 1.0,
    };
    (base * mult * 10.0).round() / 10.0
}

/// Power estimation with optional Viking difficulty multiplier (Suave 0.7x, Medio 1.0x, Hard 1.6x).
pub fn estimated_boss_power_with_diff_m(
    col: &CollectiveConfig,
    boss_type: &str,
    tier: u8,
    difficulty: Option<&str>,
) -> f64 {
    if boss_type.eq_ignore_ascii_case("viking") {
        let key_diff = difficulty
            .and_then(parse_viking_difficulty)
            .map(|d| format!("viking:{d}:{tier}"));
        if let Some(kd) = key_diff {
            if let Some(&v) = col.poder_jefes_m.get(&kd) {
                if v > 0.0 {
                    return v;
                }
            }
        }
        // Smooth Viking curve 1..=50 in Millions (M) scaled by difficulty
        let t = (tier.clamp(1, 50)) as f64;
        let base_m = 0.4 * t + 0.08 * t * t; // Lv1≈0.5M, Lv10≈12M, Lv25≈60M, Lv50≈220M (Medio)
        let dmult = match difficulty.and_then(parse_viking_difficulty) {
            Some("facil") | Some("suave") => 0.65,
            Some("dificil") | Some("hard") => 1.65,
            _ => 1.0,
        };
        return (base_m * dmult * 10.0).round() / 10.0;
    }
    estimated_boss_power_m(col, boss_type, tier)
}

/// Adaptive power + per-instance boss selection evaluation.
/// 1. First checks `check_instance_boss_allowed` (if disallowed -> `BossNotAllowedForInstance` with literal reason).
/// 2. Only counts troops from joiners that ALSO accept this boss+level+difficulty.
/// 3. Applies adaptive preset selection / safety margin (never sends troops if unsafe).
pub fn evaluate_boss_power_for_instance(
    col: &CollectiveConfig,
    acc: &AccountConfig,
    joiners: &[&AccountConfig],
    catalog: &[BossCatalogEntry],
    boss_type: &str,
    tier: u8,
    difficulty: Option<&str>,
) -> PowerAssessment {
    let boss_power_m = estimated_boss_power_with_diff_m(col, boss_type, tier, difficulty);
    let margin = col.margen_seguridad_pct.max(0.0);
    let required_power_m = ((boss_power_m * (1.0 + margin / 100.0)) * 10.0).round() / 10.0;

    if let Err(reason) = check_instance_boss_allowed_for_list(
        acc,
        col,
        catalog,
        BossListKind::Autosetter,
        boss_type,
        tier,
        difficulty,
    ) {
        return PowerAssessment {
            verdict: PowerVerdict::BossNotAllowedForInstance,
            boss_power_m,
            required_power_m,
            available_power_m: 0.0,
            plan: None,
            motivo: reason,
        };
    }

    // Filter joiners strictly against each joiner's Lista A (Unirse a rallies)!
    let allowed_joiners: Vec<&AccountConfig> = joiners
        .iter()
        .copied()
        .filter(|j| {
            j.id != acc.id
                && j.capabilities.can_join()
                && check_instance_boss_allowed_for_list(
                    j,
                    col,
                    catalog,
                    BossListKind::Unirse,
                    boss_type,
                    tier,
                    difficulty,
                )
                .is_ok()
        })
        .collect();

    // Choose plan: if instance customized Autosetter bosses (e.g. Vikingo up to 50) and has troops mode enabled,
    // allow NormalTroops even if tier exceeds legacy collective setter.nivel_max (17).
    let is_viking = boss_type.eq_ignore_ascii_case("viking");
    let setter_custom = acc.boss_selection_for(BossListKind::Autosetter).personalizada;
    let mut plan_opt = select_rally_plan_for_instance(col, acc, tier);
    if plan_opt.is_none() && acc.capabilities.can_start_troops() && (setter_custom || is_viking) {
        let preset = acc
            .capabilities
            .preset_tropas
            .unwrap_or(col.setter.preset_normal)
            .clamp(1, 8);
        plan_opt = Some(RallyDispatchPlan {
            mode: RallyDispatchMode::NormalTroops,
            preset,
            one_troop_only: false,
            general_t1: None,
            tropa_desc: format!("Tropas propias (Preset {preset})"),
            rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
            allow_farm_joiners_one_troop: col.joiner.usar_preset_una_tropa,
        });
    } else if is_viking && acc.capabilities.can_start_troops() {
        // Vikingos Lv18..21 shouldn't be misrouted to HighTierAlliance1Troop unless user ONLY has T1 enabled
        if let Some(ref p) = plan_opt {
            if p.mode == RallyDispatchMode::HighTierAlliance1Troop {
                let preset = acc
                    .capabilities
                    .preset_tropas
                    .unwrap_or(col.setter.preset_normal)
                    .clamp(1, 8);
                plan_opt = Some(RallyDispatchPlan {
                    mode: RallyDispatchMode::NormalTroops,
                    preset,
                    one_troop_only: false,
                    general_t1: None,
                    tropa_desc: format!("Tropas propias (Preset {preset})"),
                    rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
                    allow_farm_joiners_one_troop: col.joiner.usar_preset_una_tropa,
                });
            }
        }
    }

    let Some(mut plan) = plan_opt else {
        return PowerAssessment {
            verdict: PowerVerdict::ModeNotEnabled,
            boss_power_m,
            required_power_m,
            available_power_m: 0.0,
            plan: None,
            motivo: format!(
                "Instancia '{}' no tiene modo iniciar rally habilitado para {boss_type} Nv.{tier}",
                acc.nombre
            ),
        };
    };

    let joiners_power_m: f64 = allowed_joiners
        .iter()
        .map(|j| j.capabilities.poder_marcha_m.max(0.0))
        .sum();

    match plan.mode {
        RallyDispatchMode::HighTierAlliance1Troop => {
            let alliance_est = col.high_tier.alianza_poder_estimado_m.max(0.0);
            let available_power_m = ((alliance_est + joiners_power_m) * 10.0).round() / 10.0;
            if alliance_est <= 0.0 {
                let motivo = format!(
                    "INCIERTO (T1 + {}): poder de alianza no configurado ({boss_type} Nv.{tier} ≈ {boss_power_m:.1}M, necesario {required_power_m:.1}M con +{margin:.0}% margen; granjas={joiners_power_m:.1}M). No inicia en vivo sin confirmación.",
                    plan.general_t1.as_deref().unwrap_or("Nathan Green")
                );
                return PowerAssessment {
                    verdict: if col.high_tier.confirmar_t1_alianza {
                        PowerVerdict::SafeToKill
                    } else {
                        PowerVerdict::UncertainAlliancePower
                    },
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: Some(plan),
                    motivo,
                };
            }
            if available_power_m >= required_power_m {
                return PowerAssessment {
                    verdict: PowerVerdict::SafeToKill,
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: Some(plan),
                    motivo: format!(
                        "OK T1 + alianza: disponible {available_power_m:.1}M (alianza {alliance_est:.1}M + granjas {joiners_power_m:.1}M) >= necesario {required_power_m:.1}M"
                    ),
                };
            }
            PowerAssessment {
                verdict: PowerVerdict::InsufficientPower,
                boss_power_m,
                required_power_m,
                available_power_m,
                plan: None,
                motivo: format!(
                    "Poder insuficiente en modo T1 alianza para {boss_type} Nv.{tier}: disponible {available_power_m:.1}M < necesario {required_power_m:.1}M (jefe {boss_power_m:.1}M + {margin:.0}% margen)"
                ),
            }
        }
        RallyDispatchMode::NormalTroops => {
            // 1) Si Tomas configuró tropas específicas por jefe o grupo de jefes para matar en rallies,
            //    evaluamos estrictamente esa formación con el modelo adaptativo de poder.
            let cat_entry = resolve_catalog_boss(boss_type, catalog);
            let canon_id = cat_entry.map(|e| e.id.as_str()).unwrap_or(boss_type);
            let cat_opt = cat_entry.map(|e| &e.categoria);
            if let Some((rule_key, rule)) = acc.tareas.boss_hunt.resolve_kill_troop_rule(canon_id, cat_opt) {
                let rule_pwr = rule.effective_power_m();
                let available_power_m = ((rule_pwr + joiners_power_m) * 10.0).round() / 10.0;
                let desc = rule.describe_es();
                if available_power_m >= required_power_m && available_power_m > 0.0 {
                    plan.tropa_desc = format!("Tropas ({rule_key}): {desc}");
                    return PowerAssessment {
                        verdict: PowerVerdict::SafeToKill,
                        boss_power_m,
                        required_power_m,
                        available_power_m,
                        plan: Some(plan),
                        motivo: format!(
                            "OK tropas configuradas ({rule_key}): {desc} + granjas ({joiners_power_m:.1}M) = {available_power_m:.1}M >= necesario {required_power_m:.1}M"
                        ),
                    };
                }
                return PowerAssessment {
                    verdict: PowerVerdict::InsufficientPower,
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: None,
                    motivo: format!(
                        "Sin poder suficiente con las tropas configuradas ({rule_key}: {desc}) para {boss_type} Nv.{tier}: disponible {available_power_m:.1}M (tropas {rule_pwr:.1}M + granjas {joiners_power_m:.1}M) < necesario {required_power_m:.1}M (jefe {boss_power_m:.1}M + {margin:.0}% margen) — NO se manda marcha"
                    ),
                };
            }

            let mut preset_candidates: Vec<(u8, f64)> = acc
                .capabilities
                .poder_presets_m
                .iter()
                .filter(|(_, &p)| p > 0.0)
                .map(|(&slot, &p)| (slot, p))
                .collect();
            preset_candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

            if let Some(&(best_slot, best_pwr)) = preset_candidates
                .iter()
                .find(|(_, p)| p + joiners_power_m >= required_power_m)
            {
                let total = ((best_pwr + joiners_power_m) * 10.0).round() / 10.0;
                plan.preset = best_slot.clamp(1, 8);
                plan.tropa_desc = format!("Preset adaptativo {best_slot} ({best_pwr:.1}M)");
                return PowerAssessment {
                    verdict: PowerVerdict::SafeToKill,
                    boss_power_m,
                    required_power_m,
                    available_power_m: total,
                    plan: Some(plan),
                    motivo: format!(
                        "OK adaptativo: Preset {best_slot} ({best_pwr:.1}M) + granjas ({joiners_power_m:.1}M) = {total:.1}M >= necesario {required_power_m:.1}M"
                    ),
                };
            }

            let setter_max_pwr = preset_candidates
                .last()
                .map(|(_, p)| *p)
                .unwrap_or(0.0)
                .max(acc.capabilities.poder_marcha_m.max(0.0));
            let available_power_m = ((setter_max_pwr + joiners_power_m) * 10.0).round() / 10.0;

            if available_power_m >= required_power_m && available_power_m > 0.0 {
                plan.tropa_desc = format!("Tropas propias Preset {} ({setter_max_pwr:.1}M)", plan.preset);
                return PowerAssessment {
                    verdict: PowerVerdict::SafeToKill,
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: Some(plan),
                    motivo: format!(
                        "OK tropas: ejecutora {setter_max_pwr:.1}M + granjas {joiners_power_m:.1}M = {available_power_m:.1}M >= necesario {required_power_m:.1}M"
                    ),
                };
            }

            PowerAssessment {
                verdict: PowerVerdict::InsufficientPower,
                boss_power_m,
                required_power_m,
                available_power_m,
                plan: None,
                motivo: format!(
                    "Sin poder suficiente para {boss_type} Nv.{tier}: disponible {available_power_m:.1}M (ejecutora {setter_max_pwr:.1}M + granjas {joiners_power_m:.1}M) < necesario {required_power_m:.1}M (jefe {boss_power_m:.1}M + {margin:.0}% margen) — NO se mandan tropas"
                ),
            }
        }
    }
}

/// Adaptive power evaluation for a candidate setter instance and its collective's joiners.
/// - Option B (Troops): selects the smallest preset >= required power (boss * (1 + margin%)),
///   or rejects with `InsufficientPower` (NEVER sends troops if unsafe).
/// - Option A (T1 + Nathan Green): setter puts 1 T1 + Nathan Green; checks alliance + joiners power.
///   If alliance power is not entered/confirmed (`alianza_poder_estimado_m <= 0`), marks `UncertainAlliancePower`.
pub fn evaluate_boss_power(
    col: &CollectiveConfig,
    acc: &AccountConfig,
    joiners: &[&AccountConfig],
    boss_type: &str,
    tier: u8,
) -> PowerAssessment {
    let boss_power_m = estimated_boss_power_m(col, boss_type, tier);
    let margin = col.margen_seguridad_pct.max(0.0);
    let required_power_m = ((boss_power_m * (1.0 + margin / 100.0)) * 10.0).round() / 10.0;

    let Some(mut plan) = select_rally_plan_for_instance(col, acc, tier) else {
        return PowerAssessment {
            verdict: PowerVerdict::ModeNotEnabled,
            boss_power_m,
            required_power_m,
            available_power_m: 0.0,
            plan: None,
            motivo: format!("Instancia '{}' no tiene modo habilitado para Lv{tier}", acc.nombre),
        };
    };

    let joiners_power_m: f64 = joiners
        .iter()
        .filter(|j| j.id != acc.id && j.capabilities.can_join())
        .map(|j| j.capabilities.poder_marcha_m.max(0.0))
        .sum();

    match plan.mode {
        RallyDispatchMode::HighTierAlliance1Troop => {
            let alliance_est = col.high_tier.alianza_poder_estimado_m.max(0.0);
            let available_power_m = ((alliance_est + joiners_power_m) * 10.0).round() / 10.0;
            if alliance_est <= 0.0 {
                let motivo = format!(
                    "INCIERTO (T1 + {}): poder de alianza no configurado (jefe {boss_type} Lv{tier} ≈ {boss_power_m:.1}M, necesario {required_power_m:.1}M con +{margin:.0}% margen; granjas={joiners_power_m:.1}M). No inicia en vivo sin confirmación.",
                    plan.general_t1.as_deref().unwrap_or("Nathan Green")
                );
                return PowerAssessment {
                    verdict: if col.high_tier.confirmar_t1_alianza {
                        PowerVerdict::SafeToKill
                    } else {
                        PowerVerdict::UncertainAlliancePower
                    },
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: Some(plan),
                    motivo,
                };
            }
            if available_power_m >= required_power_m {
                return PowerAssessment {
                    verdict: PowerVerdict::SafeToKill,
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: Some(plan),
                    motivo: format!(
                        "OK T1 + alianza: disponible {available_power_m:.1}M (alianza {alliance_est:.1}M + granjas {joiners_power_m:.1}M) >= necesario {required_power_m:.1}M"
                    ),
                };
            }
            PowerAssessment {
                verdict: PowerVerdict::InsufficientPower,
                boss_power_m,
                required_power_m,
                available_power_m,
                plan: None,
                motivo: format!(
                    "Poder insuficiente en modo T1 alianza para {boss_type} Lv{tier}: disponible {available_power_m:.1}M < necesario {required_power_m:.1}M (jefe {boss_power_m:.1}M + {margin:.0}% margen)"
                ),
            }
        }
        RallyDispatchMode::NormalTroops => {
            // Pick the smallest configured preset that safely kills the boss (adaptive preset selection!)
            let mut preset_candidates: Vec<(u8, f64)> = acc
                .capabilities
                .poder_presets_m
                .iter()
                .filter(|(_, &p)| p > 0.0)
                .map(|(&slot, &p)| (slot, p))
                .collect();
            preset_candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

            if let Some(&(best_slot, best_pwr)) = preset_candidates
                .iter()
                .find(|(_, p)| p + joiners_power_m >= required_power_m)
            {
                let total = ((best_pwr + joiners_power_m) * 10.0).round() / 10.0;
                plan.preset = best_slot.clamp(1, 8);
                plan.tropa_desc = format!("Preset adaptativo {best_slot} ({best_pwr:.1}M)");
                return PowerAssessment {
                    verdict: PowerVerdict::SafeToKill,
                    boss_power_m,
                    required_power_m,
                    available_power_m: total,
                    plan: Some(plan),
                    motivo: format!(
                        "OK adaptativo: Preset {best_slot} ({best_pwr:.1}M) + granjas ({joiners_power_m:.1}M) = {total:.1}M >= necesario {required_power_m:.1}M"
                    ),
                };
            }

            let setter_max_pwr = preset_candidates
                .last()
                .map(|(_, p)| *p)
                .unwrap_or(0.0)
                .max(acc.capabilities.poder_marcha_m.max(0.0));
            let available_power_m = ((setter_max_pwr + joiners_power_m) * 10.0).round() / 10.0;

            if available_power_m >= required_power_m && available_power_m > 0.0 {
                plan.tropa_desc = format!("Tropas propias Preset {} ({setter_max_pwr:.1}M)", plan.preset);
                return PowerAssessment {
                    verdict: PowerVerdict::SafeToKill,
                    boss_power_m,
                    required_power_m,
                    available_power_m,
                    plan: Some(plan),
                    motivo: format!(
                        "OK tropas: ejecutora {setter_max_pwr:.1}M + granjas {joiners_power_m:.1}M = {available_power_m:.1}M >= necesario {required_power_m:.1}M"
                    ),
                };
            }

            PowerAssessment {
                verdict: PowerVerdict::InsufficientPower,
                boss_power_m,
                required_power_m,
                available_power_m,
                plan: None,
                motivo: format!(
                    "Sin poder suficiente para {boss_type} Lv{tier}: disponible {available_power_m:.1}M (ejecutora {setter_max_pwr:.1}M + granjas {joiners_power_m:.1}M) < necesario {required_power_m:.1}M (jefe {boss_power_m:.1}M + {margin:.0}% margen) — NO se mandan tropas"
                ),
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BossSource {
    VisualScout,
    ExternalApi,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BossStatus {
    Pending,
    Claimed,
    RallyActive,
    Discarded,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RallyDispatchMode {
    NormalTroops,
    HighTierAlliance1Troop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RallyDispatchPlan {
    pub mode: RallyDispatchMode,
    pub preset: u8,
    pub one_troop_only: bool,
    pub general_t1: Option<String>,
    pub tropa_desc: String,
    pub rally_minutos: u16,
    pub allow_farm_joiners_one_troop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedBoss {
    pub id: String,
    pub collective_id: String,
    pub server_id: String,
    pub boss_type: String,
    pub tier: u8,
    /// Optional Viking difficulty ("suave" | "medio" | "hard").
    #[serde(default)]
    pub difficulty: Option<String>,
    pub x: i32,
    pub y: i32,
    pub detected_at: i64,
    pub expires_at: i64,
    pub source: BossSource,
    pub reported_by: String,
    pub status: BossStatus,
    pub claimed_by: Option<String>,
    pub rally_mode: RallyDispatchMode,
    pub notes: String,
}

/// DTO for optional future external coordinate ingestion (e.g. iScout official API).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalBossInput {
    pub collective_key: String,
    pub server_id: String,
    pub boss_type: String,
    pub tier: u8,
    #[serde(default)]
    pub difficulty: Option<String>,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub ttl_segundos: Option<i64>,
    #[serde(default)]
    pub source_label: Option<String>,
}

/// Trait interface for future official external coordinate providers (local credentials only).
pub trait ExternalBossProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn validate_local_config(&self, cfg: &IScoutSourceConfig) -> Result<(), String>;
}

/// Stub provider validating local-only iScout API configuration (no scraping, no cloud relay).
pub struct LocalIScoutApiProvider;

impl ExternalBossProvider for LocalIScoutApiProvider {
    fn provider_name(&self) -> &'static str {
        "iscout_official_api_local"
    }

    fn validate_local_config(&self, cfg: &IScoutSourceConfig) -> Result<(), String> {
        if !cfg.enabled {
            return Err("Fuente externa desactivada".into());
        }
        let url = cfg.api_base_url.trim();
        if !url.starts_with("https://") {
            return Err("api_base_url debe usar HTTPS".into());
        }
        let Some(cred_path) = cfg.local_credentials_path.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Err("Falta local_credentials_path (credenciales solo locales en este PC)".into());
        };
        if !std::path::Path::new(cred_path).is_file() {
            return Err(format!("No existe el fichero local de credenciales: {cred_path}"));
        }
        Ok(())
    }
}

/// Constant-time comparison for local collective keys.
pub fn keys_match(a: &str, b: &str) -> bool {
    let ab = a.trim().as_bytes();
    let bb = b.trim().as_bytes();
    if ab.is_empty() || ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn servers_match(a: &str, b: &str) -> bool {
    let aa = a.trim().to_ascii_lowercase();
    let bb = b.trim().to_ascii_lowercase();
    !aa.is_empty() && aa == bb
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MembershipError {
    NoCollectiveConfigured,
    CollectiveNotFound(String),
    CollectiveDisabled(String),
    EmergencyStopped(String),
    MissingOrInvalidKey(String),
    ServerMismatch {
        collective_id: String,
        instance_server: String,
        collective_server: String,
    },
}

impl std::fmt::Display for MembershipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoCollectiveConfigured => {
                write!(f, "Sin colectivo asignado — instancia excluida de rallies coordinados")
            }
            Self::CollectiveNotFound(id) => {
                write!(f, "Colectivo '{id}' no existe — instancia excluida")
            }
            Self::CollectiveDisabled(id) => {
                write!(f, "Colectivo '{id}' está desactivado")
            }
            Self::EmergencyStopped(id) => {
                write!(f, "Colectivo '{id}' en PARADA DE EMERGENCIA")
            }
            Self::MissingOrInvalidKey(id) => {
                write!(f, "Clave de colectivo '{id}' vacía o no coincide — instancia bloqueada")
            }
            Self::ServerMismatch {
                collective_id,
                instance_server,
                collective_server,
            } => write!(
                f,
                "Servidor no coincide en colectivo '{collective_id}' (instancia='{}' != colectivo='{}') — operación bloqueada",
                if instance_server.is_empty() { "sin_servidor" } else { instance_server },
                if collective_server.is_empty() { "sin_servidor" } else { collective_server }
            ),
        }
    }
}

/// Strictly validates that an instance belongs to an active collective with matching key & server.
pub fn validate_membership<'a>(
    acc: &AccountConfig,
    collectives: &'a HashMap<String, CollectiveConfig>,
) -> Result<&'a CollectiveConfig, MembershipError> {
    let Some(cid) = acc.collective_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(MembershipError::NoCollectiveConfigured);
    };
    let Some(col) = collectives.get(cid) else {
        return Err(MembershipError::CollectiveNotFound(cid.to_string()));
    };
    if col.parada_emergencia {
        return Err(MembershipError::EmergencyStopped(cid.to_string()));
    }
    if !col.activo {
        return Err(MembershipError::CollectiveDisabled(cid.to_string()));
    }
    if !keys_match(&acc.collective_key, &col.key) {
        return Err(MembershipError::MissingOrInvalidKey(cid.to_string()));
    }
    if !servers_match(&acc.server_id, &col.server_id) {
        return Err(MembershipError::ServerMismatch {
            collective_id: cid.to_string(),
            instance_server: acc.server_id.clone(),
            collective_server: col.server_id.clone(),
        });
    }
    Ok(col)
}

/// Decides Normal (Option B) vs High-Tier Alliance 1-Troop + Nathan Green (Option A)
/// at the collective level for a given boss tier.
pub fn select_rally_plan(col: &CollectiveConfig, tier: u8) -> RallyDispatchPlan {
    if col.high_tier.activo
        && tier >= col.high_tier.nivel_min
        && tier <= col.high_tier.nivel_max
    {
        let gen = if col.high_tier.general_t1.trim().is_empty() {
            "Nathan Green".to_string()
        } else {
            col.high_tier.general_t1.trim().to_string()
        };
        RallyDispatchPlan {
            mode: RallyDispatchMode::HighTierAlliance1Troop,
            preset: col.high_tier.setter_preset_una_tropa.clamp(1, 8),
            one_troop_only: col.high_tier.setter_una_tropa,
            general_t1: Some(gen),
            tropa_desc: "1 tropa T1".into(),
            rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
            allow_farm_joiners_one_troop: col.high_tier.permitir_granjas_una_tropa,
        }
    } else {
        RallyDispatchPlan {
            mode: RallyDispatchMode::NormalTroops,
            preset: col.setter.preset_normal.clamp(1, 8),
            one_troop_only: false,
            general_t1: None,
            tropa_desc: format!("Preset {} (tropas propias)", col.setter.preset_normal.clamp(1, 8)),
            rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
            allow_farm_joiners_one_troop: col.joiner.usar_preset_una_tropa,
        }
    }
}

/// Evaluates whether a specific instance (with its combinable capabilities and optional
/// per-instance preset/general overrides) can initiate a rally for a queued boss of `tier`.
pub fn select_rally_plan_for_instance(
    col: &CollectiveConfig,
    acc: &AccountConfig,
    tier: u8,
) -> Option<RallyDispatchPlan> {
    let caps = &acc.capabilities;
    if caps.desactivada {
        return None;
    }
    let in_high_range = tier >= col.high_tier.nivel_min && tier <= col.high_tier.nivel_max;
    let in_normal_range = tier >= col.setter.nivel_min && tier <= col.setter.nivel_max;

    // Option A: High-tier alliance rally with 1 T1 soldier + Nathan Green
    if caps.can_start_t1() && in_high_range && (col.high_tier.activo || !caps.can_start_troops()) {
        let preset = caps
            .preset_t1
            .unwrap_or(col.high_tier.setter_preset_una_tropa)
            .clamp(1, 8);
        let gen = if !caps.general_t1.trim().is_empty() {
            caps.general_t1.trim().to_string()
        } else if !col.high_tier.general_t1.trim().is_empty() {
            col.high_tier.general_t1.trim().to_string()
        } else {
            "Nathan Green".to_string()
        };
        return Some(RallyDispatchPlan {
            mode: RallyDispatchMode::HighTierAlliance1Troop,
            preset,
            one_troop_only: col.high_tier.setter_una_tropa,
            general_t1: Some(gen),
            tropa_desc: format!("1 tropa T1 (Preset {preset})"),
            rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
            allow_farm_joiners_one_troop: col.high_tier.permitir_granjas_una_tropa,
        });
    }

    // Option B: Normal rally with own troops preset
    if caps.can_start_troops() && in_normal_range {
        let preset = caps
            .preset_tropas
            .unwrap_or(col.setter.preset_normal)
            .clamp(1, 8);
        return Some(RallyDispatchPlan {
            mode: RallyDispatchMode::NormalTroops,
            preset,
            one_troop_only: false,
            general_t1: None,
            tropa_desc: format!("Tropas propias (Preset {preset})"),
            rally_minutos: crate::models::ENFORCED_RALLY_MINUTES,
            allow_farm_joiners_one_troop: col.joiner.usar_preset_una_tropa,
        });
    }

    None
}

/// Strictly ensures the boss name maps to a known PvE monster/boss (never players/cities).
pub fn sanitize_pve_boss(raw: &str) -> Option<&'static str> {
    let low = i18n::normalize(raw);
    for forbidden in [
        "player", "jugador", "keep", "castillo", "city", "ciudad", "subordinate",
        "subordinada", "throne", "trono", "relic", "reliquia", "farm", "sawmill",
        "quarry", "mine", "pvp", "jcj",
    ] {
        if low.contains(forbidden) {
            return None;
        }
    }
    if let Some((id,_))=i18n::ALL_BOSSES.iter().find(|(id,_)|*id==low) {return Some(*id)}
    match low.as_str() {
        "pan_ground"=>Some("pan_ground"), "pan_ranged"=>Some("pan_ranged"), "pan_mounted"=>Some("pan_mounted"),
        _=>i18n::canonical_boss(raw)
    }
}

/// Returns true if an OCR card appears to belong to a player, city, keep, or PvP target.
pub fn is_player_or_city_card(toks: &[OcrToken]) -> bool {
    let low = i18n::join_tokens(toks);
    [
        "monarch", "monarca", "alliance:", "alianza:", "scout", "explorar",
        "reinforce", "reforzar", "occupy", "ocupar", "subordinate city",
        "ciudad subordinada", "keep lv", "castillo nv", "power:", "poder:",
        "player", "jugador",
    ]
    .iter()
    .any(|k| low.contains(k))
}

/// Extract boss tier/level from OCR text like "Lv18", "Lv. 19", "Nv.20", "Level 21", "B19".
pub fn explicit_tier(text: &str) -> Option<u8> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)(?:lvl|lv|nv|nivel|level|\bb)\.?\s*(\d{1,2})\b").unwrap());
    let mut found = re.captures_iter(text).filter_map(|m| m[1].parse::<u8>().ok());
    let first = found.next()?;
    ((1..=50).contains(&first) && found.all(|n| n == first)).then_some(first)
}

pub fn check_target_text(acc: &AccountConfig, col: &CollectiveConfig, catalog: &[BossCatalogEntry],
    kind: BossListKind, text: &str) -> Result<u8, String> {
    let entry = resolve_catalog_boss(text, catalog).ok_or("Jefe sin identificar")?;
    let tier = explicit_tier(text)
        .or_else(|| entry.resolve_variant_tier(text))
        .or(entry.nivel_fijo)
        .ok_or("Nivel sin verificar")?;
    check_instance_boss_allowed_for_list(acc, col, catalog, kind, &entry.id, tier, parse_viking_difficulty(text))?;
    Ok(tier)
}

pub fn defeated_target(ts:&[OcrToken], catalog:&[BossCatalogEntry]) -> Option<(String,u8,(i32,i32))> {
    let xy=i18n::target_coords(ts)?;
    if is_player_or_city_card(ts) || !ts.iter().any(|t|t.conf>=0.9 && matches!(
        i18n::normalize(&t.text).as_str(),"victory"|"victoria"|"monster defeated"|"monstruo derrotado"|"jefe derrotado"|"boss defeated")) {return None}
    let mut targets=ts.iter().filter(|t|t.conf>=0.88).filter_map(|t|{
        let e=resolve_catalog_boss(&t.text,catalog)?;
        let tier=explicit_tier(&t.text).or(e.nivel_fijo)?;
        Some((e.id.clone(),tier,xy))
    });
    let target=targets.next()?;
    targets.all(|t|t==target).then_some(target)
}

pub fn parse_boss_tier(text: &str) -> Option<u8> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(?:\b(?:lv|lvl|nv|nivel|level|b)\.?\s*|\b)(\d{1,2})\b").unwrap()
    });
    let norm = i18n::normalize(text);
    // Prefer explicit level prefixes first.
    static RE_PREF: OnceLock<Regex> = OnceLock::new();
    let re_pref = RE_PREF.get_or_init(|| {
        Regex::new(r"(?i)(?:lv|lvl|nv|nivel|level|b)\.?\s*(\d{1,2})\b").unwrap()
    });
    if let Some(c) = re_pref.captures(&norm) {
        if let Ok(v) = c[1].parse::<u8>() {
            if (1..=50).contains(&v) {
                return Some(v);
            }
        }
    }
    for c in re.captures_iter(&norm) {
        if let Ok(v) = c[1].parse::<u8>() {
            if (1..=50).contains(&v) {
                return Some(v);
            }
        }
    }
    None
}

/// Verify that an opened target card matches the expected PvE boss name and tier
/// AND is definitely not a player or city.
pub fn verify_boss_card(toks: &[OcrToken], expected_boss: &str, expected_tier: u8) -> Result<(), String> {
    if toks.is_empty() {
        return Err("Tarjeta vacía / sin OCR legible".into());
    }
    if is_player_or_city_card(toks) {
        return Err("SEGURIDAD: tarjeta corresponde a jugador/ciudad/subordinada, descartada".into());
    }
    let joined = i18n::join_tokens(toks);
    let Some(found_boss) = sanitize_pve_boss(&joined) else {
        return Err("No se detectó un jefe PvE válido en la tarjeta (posiblemente muerto o desaparecido)".into());
    };
    if !found_boss.eq_ignore_ascii_case(expected_boss) {
        return Err(format!(
            "Jefe en tarjeta ('{found_boss}') no coincide con el encolado ('{expected_boss}')"
        ));
    }
    if expected_tier > 0 {
        if let Some(found_tier) = parse_boss_tier(&joined) {
            if found_tier != expected_tier {
                return Err(format!(
                    "Rango en tarjeta (Lv{found_tier}) no coincide con el encolado (Lv{expected_tier})"
                ));
            }
        }
    }
    Ok(())
}

/// Per-collective isolated boss queues + priority rally timestamps.
#[derive(Debug, Default)]
pub struct CollectiveQueues {
    queues: HashMap<String, Vec<QueuedBoss>>,
    seq: u64,
    /// Last timestamp a setter launched a rally in this collective (for fast parallel joiner wakeup).
    pub priority_until: HashMap<String, i64>,
}

impl CollectiveQueues {
    pub fn purge_expired(&mut self, collective_id: &str, now: i64) -> usize {
        let Some(list) = self.queues.get_mut(collective_id) else {
            return 0;
        };
        let before = list.len();
        list.retain(|b| now < b.expires_at && now < b.detected_at + 1800
            && matches!(b.status, BossStatus::Pending | BossStatus::Claimed | BossStatus::RallyActive));
        before - list.len()
    }

    pub fn sweep(&mut self, now:i64) {
        for id in self.queues.keys().cloned().collect::<Vec<_>>() {
            self.purge_expired(&id, now);
        }
    }

    pub fn claim_visible(&mut self, cid:&str, id:&str, setter:&str, now:i64) -> bool {
        self.purge_expired(cid,now);
        let Some(item) = self.queues.get_mut(cid).and_then(|q|q.iter_mut().find(|b|b.id==id && b.status==BossStatus::Pending)) else {return false};
        item.status=BossStatus::Claimed;
        item.claimed_by=Some(setter.to_string());
        true
    }

    pub fn finish_at(&mut self, cid:&str, boss:&str, tier:u8, xy:(i32,i32)) -> bool {
        let Some(q)=self.queues.get_mut(cid) else {return false};
        let before=q.len();
        q.retain(|b| !(b.boss_type==boss && b.tier==tier && (b.x,b.y)==xy));
        q.len()!=before
    }

    pub fn list(&self, collective_id: &str) -> Vec<QueuedBoss> {
        self.queues.get(collective_id).cloned().unwrap_or_default()
    }

    pub fn clear(&mut self, collective_id: &str) -> usize {
        self.queues.remove(collective_id).map(|v| v.len()).unwrap_or(0)
    }

    pub fn has_active_rally(&self, collective_id: &str, boss_type: &str, x: i32, y: i32, now: i64) -> bool {
        self.queues.get(collective_id).is_some_and(|list| {
            list.iter().any(|b| {
                b.status == BossStatus::RallyActive
                    && now < b.expires_at
                    && b.boss_type.eq_ignore_ascii_case(boss_type)
                    && (b.x - x).abs() <= 2
                    && (b.y - y).abs() <= 2
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue(
        &mut self,
        col: &CollectiveConfig,
        server_id: &str,
        raw_boss: &str,
        tier: u8,
        x: i32,
        y: i32,
        source: BossSource,
        reported_by: &str,
        ttl_override: Option<i64>,
        now: i64,
    ) -> Result<QueuedBoss, String> {
        let diff = parse_viking_difficulty(raw_boss);
        self.enqueue_with_difficulty(
            col,
            server_id,
            raw_boss,
            tier,
            diff,
            x,
            y,
            source,
            reported_by,
            ttl_override,
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_with_difficulty(
        &mut self,
        col: &CollectiveConfig,
        server_id: &str,
        raw_boss: &str,
        tier: u8,
        difficulty: Option<&str>,
        x: i32,
        y: i32,
        source: BossSource,
        reported_by: &str,
        ttl_override: Option<i64>,
        now: i64,
    ) -> Result<QueuedBoss, String> {
        if col.parada_emergencia {
            return Err(format!("Colectivo '{}' en parada de emergencia", col.id));
        }
        if !col.activo {
            return Err(format!("Colectivo '{}' desactivado", col.id));
        }
        if !servers_match(server_id, &col.server_id) {
            return Err(format!(
                "Servidor '{}' no coincide con colectivo '{}' ('{}')",
                server_id, col.id, col.server_id
            ));
        }
        let Some(canon) = sanitize_pve_boss(raw_boss) else {
            return Err(format!(
                "Objetivo '{raw_boss}' rechazado: solo se permiten jefes/monstruos PvE"
            ));
        };
        let norm_diff = difficulty
            .and_then(parse_viking_difficulty)
            .or_else(|| parse_viking_difficulty(raw_boss))
            .map(String::from);
        // Allow Vikingos up to level 50 even if legacy collective filtros.nivel_max is 21
        if !canon.eq_ignore_ascii_case("viking") || tier > 50 {
            is_boss_selected(col, canon, tier)?;
        }
        if col.filtros.distancia_max > 0 {
            if let (Some(hx), Some(hy)) = (col.filtros.hive_x, col.filtros.hive_y) {
                let dist = (((x - hx).pow(2) + (y - hy).pow(2)) as f64).sqrt();
                if dist > col.filtros.distancia_max as f64 {
                    return Err(format!(
                        "Distancia {:.0} > máximo {} desde colmena ({hx},{hy})",
                        dist, col.filtros.distancia_max
                    ));
                }
            }
        }

        self.purge_expired(&col.id, now);
        let list = self.queues.entry(col.id.clone()).or_default();
        if list.iter().any(|b| {
            matches!(b.status, BossStatus::Pending | BossStatus::Claimed | BossStatus::RallyActive)
                && b.boss_type.eq_ignore_ascii_case(canon)
                && (b.x - x).abs() <= 2
                && (b.y - y).abs() <= 2
        }) {
            return Err(format!(
                "Duplicado omitido: {canon} Lv{tier} en ({x},{y}) ya existe en la cola de '{}'",
                col.id
            ));
        }

        self.seq += 1;
        let ttl = ttl_override.unwrap_or(1800).clamp(30, 1800);
        let plan = select_rally_plan(col, tier);
        let item = QueuedBoss {
            id: format!("boss_{}_{}", col.id, self.seq),
            collective_id: col.id.clone(),
            server_id: col.server_id.clone(),
            boss_type: canon.to_string(),
            tier,
            difficulty: norm_diff,
            x,
            y,
            detected_at: now,
            expires_at: now + ttl,
            source,
            reported_by: reported_by.to_string(),
            status: BossStatus::Pending,
            claimed_by: None,
            rally_mode: plan.mode,
            notes: String::new(),
        };
        list.push(item.clone());
        Ok(item)
    }

    /// Returns all entries in this collective sorted by effective priority
    /// (manual priority rules first -> highest level descending -> closest to hive -> oldest).
    pub fn list_prioritized(&self, col: &CollectiveConfig) -> Vec<QueuedBoss> {
        let mut items = self.list(&col.id);
        items.sort_by_key(|b| boss_priority_key(col, b));
        items
    }

    /// Claim the highest-priority valid `Pending` boss in this collective's queue that matches
    /// THIS instance's per-account boss selection, rally-start mode(s), AND adaptive power check.
    pub fn claim_next_prioritized_safe(
        &mut self,
        col: &CollectiveConfig,
        acc: &AccountConfig,
        joiners: &[&AccountConfig],
        now: i64,
    ) -> (Option<(QueuedBoss, RallyDispatchPlan, PowerAssessment)>, Vec<String>) {
        let cat = default_boss_catalog();
        self.claim_next_prioritized_safe_with_catalog(col, acc, joiners, &cat, now)
    }

    /// Same as `claim_next_prioritized_safe`, using the live editable boss catalog.
    /// Bosses rejected by THIS instance's personal selection remain `Pending` for other instances!
    pub fn claim_next_prioritized_safe_with_catalog(
        &mut self,
        col: &CollectiveConfig,
        acc: &AccountConfig,
        joiners: &[&AccountConfig],
        catalog: &[BossCatalogEntry],
        now: i64,
    ) -> (Option<(QueuedBoss, RallyDispatchPlan, PowerAssessment)>, Vec<String>) {
        self.purge_expired(&col.id, now);
        let mut skipped = Vec::new();
        let Some(list) = self.queues.get_mut(&col.id) else {
            return (None, skipped);
        };
        let active_coords: Vec<(String, i32, i32)> = list
            .iter()
            .filter(|b| b.status == BossStatus::RallyActive && now < b.expires_at)
            .map(|b| (b.boss_type.clone(), b.x, b.y))
            .collect();

        // Build priority-sorted indices of Pending entries (highest priority first!)
        let mut order: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, b)| b.status == BossStatus::Pending)
            .map(|(i, _)| i)
            .collect();
        order.sort_by_key(|&i| boss_priority_key(col, &list[i]));

        for idx in order {
            let b = &mut list[idx];
            if !b.boss_type.eq_ignore_ascii_case("viking") {
                if let Err(reason) = is_boss_selected(col, &b.boss_type, b.tier) {
                    b.status = BossStatus::Discarded;
                    b.notes = reason.clone();
                    skipped.push(reason);
                    continue;
                }
            }
            let dup_active = active_coords.iter().any(|(bt, ax, ay)| {
                bt.eq_ignore_ascii_case(&b.boss_type) && (b.x - ax).abs() <= 2 && (b.y - ay).abs() <= 2
            });
            if dup_active {
                b.status = BossStatus::Discarded;
                b.notes = "Ya existe rally activo para este jefe".into();
                continue;
            }
            let assess = evaluate_boss_power_for_instance(
                col,
                acc,
                joiners,
                catalog,
                &b.boss_type,
                b.tier,
                b.difficulty.as_deref(),
            );
            match assess.verdict {
                PowerVerdict::SafeToKill => {
                    if let Some(plan) = assess.plan.clone() {
                        b.status = BossStatus::Claimed;
                        b.claimed_by = Some(acc.nombre.clone());
                        b.rally_mode = plan.mode.clone();
                        return (Some((b.clone(), plan, assess)), skipped);
                    }
                }
                PowerVerdict::BossNotAllowedForInstance => {
                    // Leave Pending for another instance whose selection allows this boss/level!
                    skipped.push(assess.motivo);
                    continue;
                }
                PowerVerdict::InsufficientPower | PowerVerdict::UncertainAlliancePower => {
                    skipped.push(assess.motivo);
                    continue;
                }
                PowerVerdict::ModeNotEnabled => {
                    continue;
                }
            }
        }
        (None, skipped)
    }

    /// Claim the first valid `Pending` boss in this collective's queue that matches
    /// THIS instance's enabled rally-start mode(s) (Option A T1 + Nathan Green and/or Option B troops).
    /// Bosses for other modes stay `Pending` for other instances in the same collective.
    pub fn claim_next_matching(
        &mut self,
        col: &CollectiveConfig,
        acc: &AccountConfig,
        now: i64,
    ) -> Option<(QueuedBoss, RallyDispatchPlan)> {
        self.purge_expired(&col.id, now);
        let list = self.queues.get_mut(&col.id)?;
        let active_coords: Vec<(String, i32, i32)> = list
            .iter()
            .filter(|b| b.status == BossStatus::RallyActive && now < b.expires_at)
            .map(|b| (b.boss_type.clone(), b.x, b.y))
            .collect();

        let mut order: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, b)| b.status == BossStatus::Pending)
            .map(|(i, _)| i)
            .collect();
        order.sort_by_key(|&i| boss_priority_key(col, &list[i]));

        for idx in order {
            let b = &mut list[idx];
            let dup_active = active_coords.iter().any(|(bt, ax, ay)| {
                bt.eq_ignore_ascii_case(&b.boss_type) && (b.x - ax).abs() <= 2 && (b.y - ay).abs() <= 2
            });
            if dup_active {
                b.status = BossStatus::Discarded;
                b.notes = "Ya existe rally activo para este jefe".into();
                continue;
            }
            if let Some(plan) = select_rally_plan_for_instance(col, acc, b.tier) {
                b.status = BossStatus::Claimed;
                b.claimed_by = Some(acc.nombre.clone());
                b.rally_mode = plan.mode.clone();
                return Some((b.clone(), plan));
            }
        }
        None
    }

    /// Claim the first valid `Pending` boss in this collective's queue (never crosses collectives!).
    pub fn claim_next(&mut self, collective_id: &str, setter_name: &str, now: i64) -> Option<QueuedBoss> {
        self.purge_expired(collective_id, now);
        let list = self.queues.get_mut(collective_id)?;
        let active_coords: Vec<(String, i32, i32)> = list
            .iter()
            .filter(|b| b.status == BossStatus::RallyActive && now < b.expires_at)
            .map(|b| (b.boss_type.clone(), b.x, b.y))
            .collect();

        for b in list.iter_mut() {
            if b.status != BossStatus::Pending {
                continue;
            }
            let dup_active = active_coords.iter().any(|(bt, ax, ay)| {
                bt.eq_ignore_ascii_case(&b.boss_type) && (b.x - ax).abs() <= 2 && (b.y - ay).abs() <= 2
            });
            if dup_active {
                b.status = BossStatus::Discarded;
                b.notes = "Ya existe rally activo para este jefe".into();
                continue;
            }
            b.status = BossStatus::Claimed;
            b.claimed_by = Some(setter_name.to_string());
            return Some(b.clone());
        }
        None
    }

    pub fn mark_rally_active(&mut self, collective_id: &str, boss_id: &str, rally_secs: i64, priority_window: i64, now: i64) {
        if let Some(list) = self.queues.get_mut(collective_id) {
            if let Some(b) = list.iter_mut().find(|b| b.id == boss_id) {
                b.status = BossStatus::RallyActive;
                b.expires_at = (now + rally_secs).max(b.expires_at).min(b.detected_at + 1800);
            }
        }
        self.priority_until.insert(collective_id.to_string(), now + priority_window.max(10));
    }

    pub fn discard(&mut self, collective_id: &str, boss_id: &str, reason: impl Into<String>) {
        if let Some(list) = self.queues.get_mut(collective_id) {
            if let Some(b) = list.iter_mut().find(|b| b.id == boss_id) {
                b.status = BossStatus::Discarded;
                b.notes = reason.into();
            }
        }
    }

    pub fn is_priority_active(&self, collective_id: &str, now: i64) -> bool {
        self.priority_until.get(collective_id).is_some_and(|&until| now <= until)
    }

    pub fn trigger_priority(&mut self, collective_id: &str, window_secs: i64, now: i64) {
        self.priority_until.insert(collective_id.to_string(), now + window_secs.max(10));
    }
}

/// Optional helper to map initial roles if matching accounts exist (NO hardcoded logic in engine!).
pub fn suggested_role_for_name(name: &str) -> InstanceRole {
    let low = i18n::normalize(name);
    if low.contains("tom jr") || low.contains("tom junior") || low.contains("don jr") || low.contains("don junior") {
        InstanceRole::Scout
    } else if low.contains("sanman chefi") || low.contains("salman shefi") {
        InstanceRole::Setter
    } else {
        InstanceRole::Joiner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AccountTasks, InstanceCapabilities, RoleProfile};

    fn make_acc(id: &str, name: &str, col_id: Option<&str>, key: &str, server: &str, role: InstanceRole) -> AccountConfig {
        AccountConfig {
            id: id.into(),
            nombre: name.into(),
            device: format!("127.0.0.1:5555"),
            puerto: 5555,
            rol: RoleProfile::Farm,
            evony_pkg: "com.topgamesinc.evony".into(),
            width: 540,
            height: 960,
            modo: "rally".into(),
            corriendo: true,
            tareas: AccountTasks::default(),
            capabilities: InstanceCapabilities::from_legacy_role(&role),
            rally_role: role,
            collective_id: col_id.map(str::to_string),
            collective_key: key.into(),
            server_id: server.into(),
            seleccion_jefes: Default::default(),
            seleccion_jefes_unirse: Default::default(),
            seleccion_jefes_setter: Default::default(),
            listas_jefes_migradas: false,
            perfil_actualizado_en: String::new(),
        }
    }

    #[test]
    fn setter_route_filters_and_claims_only_compatible_reports(){
        let mut group=make_collective("srv397","397","test",false);
        group.filtros.nivel_min=1;
        group.filtros.distancia_max=0;
        let mut a=make_acc("a","Setter",Some("srv397"),"test","397",InstanceRole::Setter);
        a.capabilities.iniciar_rally_t1=true;
        a.capabilities.desactivada=false;
        a.tareas.operaciones.crear=true;
        group.high_tier.alianza_poder_estimado_m=500.;
        a.tareas.operaciones.una_t1=true;
        let mut q=CollectiveQueues::default();
        let b=q.enqueue_with_difficulty(&group,"397","ymir",5,None,111,222,BossSource::VisualScout,"Scout",Some(1800),100).unwrap();
        let next=|q:&CollectiveQueues,a:&AccountConfig,now|crate::setter_route::next(q,&group,a,&[],now);
        assert!(next(&q,&a,101).is_some());
        assert!(next(&q,&a,1901).is_none());
        a.server_id="239".into();assert!(next(&q,&a,101).is_none());
        a.server_id="397".into();a.tareas.operaciones.una_t1=false;
        assert!(next(&q,&a,101).is_none());
        a.capabilities.iniciar_rally_tropas=true;
        a.tareas.boss_hunt.formaciones.insert("marcha_1".into(),crate::models::SetterFormation{tipo:"caballeria".into(),nivel:16,cantidad:1000000,principal:"Test".into(),asistente:String::new()});
        a.capabilities.poder_marcha_m=0.1;
        assert!(next(&q,&a,101).is_none());
        a.capabilities.poder_marcha_m=500.;
        assert_eq!(next(&q,&a,101).unwrap().id,b.id);
        assert!(q.claim_visible("srv397",&b.id,"Setter",102));
        assert!(next(&q,&a,103).is_none());
        assert!(!q.claim_visible("srv397",&b.id,"Otro",103));
    }

    fn make_collective(id: &str, server: &str, key: &str, high_tier_on: bool) -> CollectiveConfig {
        CollectiveConfig {
            id: id.into(),
            nombre: format!("Colectivo {server}"),
            server_id: server.into(),
            key: key.into(),
            key_fingerprint: String::new(),
            activo: true,
            parada_emergencia: false,
            margen_seguridad_pct: 15.0,
            poder_jefes_m: HashMap::new(),
            seleccion_jefes: BossSelectionConfig {
                seleccion_personalizada: false,
                jefes_activos: i18n::ALL_BOSSES.iter().map(|(c, _)| (*c).to_string()).collect(),
                niveles_activos: Vec::new(),
                prioridad_manual: Vec::new(),
            },
            filtros: ScoutFilters {
                nivel_min: 10,
                nivel_max: 22,
                distancia_max: 100,
                hive_x: Some(500),
                hive_y: Some(500),
                ..Default::default()
            },
            setter: SetterConfig {
                preset_normal: 2,
                nivel_min: 1,
                nivel_max: 17,
                rally_minutos: 5,
                stamina_min: 100,
            },
            high_tier: HighTierModeConfig {
                activo: high_tier_on,
                nivel_min: 18,
                nivel_max: 21,
                setter_una_tropa: true,
                general_t1: "Nathan Green".into(),
                setter_preset_una_tropa: 8,
                rally_minutos: 10,
                permitir_granjas_una_tropa: true,
                alianza_poder_estimado_m: 0.0,
                confirmar_t1_alianza: false,
            },
            ..Default::default()
        }
    }

    #[test]
    fn enforces_strict_collective_key_and_server_isolation() {
        let mut cols = HashMap::new();
        cols.insert("srv1".into(), make_collective("srv1", "S1001", "clave-alfa", true));
        cols.insert("srv2".into(), make_collective("srv2", "S2002", "clave-beta", false));

        let valid = make_acc("a1", "TOM Jr", Some("srv1"), "clave-alfa", "S1001", InstanceRole::Scout);
        assert!(validate_membership(&valid, &cols).is_ok());

        let bad_key = make_acc("a2", "Fake", Some("srv1"), "wrong", "S1001", InstanceRole::Joiner);
        assert!(matches!(validate_membership(&bad_key, &cols), Err(MembershipError::MissingOrInvalidKey(_))));

        let no_col = make_acc("a3", "Unassigned", None, "", "S1001", InstanceRole::Joiner);
        assert!(matches!(validate_membership(&no_col, &cols), Err(MembershipError::NoCollectiveConfigured)));

        let wrong_srv = make_acc("a4", "CrossSrv", Some("srv1"), "clave-alfa", "S2002", InstanceRole::Setter);
        assert!(matches!(validate_membership(&wrong_srv, &cols), Err(MembershipError::ServerMismatch { .. })));

        // Boss enqueued in srv1 NEVER leaks to srv2!
        let mut queues = CollectiveQueues::default();
        let b1 = queues
            .enqueue(
                &cols["srv1"],
                "S1001",
                "Ymir",
                19,
                510,
                520,
                BossSource::VisualScout,
                "TOM Jr",
                None,
                1000,
            )
            .unwrap();
        assert_eq!(b1.rally_mode, RallyDispatchMode::HighTierAlliance1Troop);
        assert!(queues.claim_next("srv2", "Setter2", 1005).is_none());
        let claimed = queues.claim_next("srv1", "SANMAN CHEFI", 1005).unwrap();
        assert_eq!(claimed.id, b1.id);
        assert_eq!(claimed.server_id, "S1001");
    }

    #[test]
    fn separates_normal_and_high_tier_18_to_21_modes() {
        let col = make_collective("srv1", "S1001", "clave-alfa", true);
        let normal = select_rally_plan(&col, 15);
        assert_eq!(normal.mode, RallyDispatchMode::NormalTroops);
        assert!(!normal.one_troop_only);
        assert_eq!(normal.preset, 2);
        assert_eq!(normal.rally_minutos, 5);

        let high = select_rally_plan(&col, 19);
        assert_eq!(high.mode, RallyDispatchMode::HighTierAlliance1Troop);
        assert!(high.one_troop_only);
        assert_eq!(high.preset, 8);
        // Even if legacy struct had rally_minutos=10, high-tier rallies are strictly enforced to 5 min
        assert_eq!(high.rally_minutos, 5);
        assert!(high.allow_farm_joiners_one_troop);
    }

    #[test]
    fn deduplicates_expires_and_rejects_players_or_cities() {
        let col = make_collective("srv1", "S1001", "clave-alfa", true);
        let mut q = CollectiveQueues::default();

        // Reject players/cities strictly
        assert!(q
            .enqueue(&col, "S1001", "Player Keep Lv19", 19, 505, 505, BossSource::VisualScout, "TOM Jr", None, 1000)
            .is_err());

        // Reject out-of-range distance
        assert!(q
            .enqueue(&col, "S1001", "Cerberus", 14, 900, 900, BossSource::VisualScout, "TOM Jr", None, 1000)
            .is_err());

        // Enqueue valid boss + reject duplicate within ±2 tiles
        let b = q
            .enqueue(&col, "S1001", "Cerberus", 14, 510, 510, BossSource::VisualScout, "TOM Jr", Some(60), 1000)
            .unwrap();
        assert!(q
            .enqueue(&col, "S1001", "Cerberus", 14, 511, 510, BossSource::VisualScout, "TOM Jr", Some(60), 1010)
            .is_err());

        // Mark rally active -> prevents duplicate rally
        q.mark_rally_active("srv1", &b.id, 300, 25, 1015);
        assert!(q.has_active_rally("srv1", "cerberus", 510, 510, 1020));
        assert!(q.is_priority_active("srv1", 1030));
        assert!(!q.is_priority_active("srv1", 1050));

        // Expiration purges old bosses
        let _b2 = q
            .enqueue(&col, "S1001", "Hydra", 18, 520, 520, BossSource::ExternalApi, "iScout", Some(30), 2000)
            .unwrap();
        assert!(q.claim_next("srv1", "SANMAN CHEFI", 2035).is_none());
    }

    #[test]
    fn verifies_boss_card_and_blocks_player_keep() {
        let tok = |text: &str| OcrToken { text: text.into(), x: 200, y: 200, conf: 0.95 };
        assert!(verify_boss_card(&[tok("Ymir"), tok("Lv19"), tok("Rally")], "ymir", 19).is_ok());
        assert!(verify_boss_card(&[tok("Ymir"), tok("Lv15")], "ymir", 19).is_err());
        assert!(verify_boss_card(&[tok("Cerberus"), tok("Lv19")], "ymir", 19).is_err());
        assert!(verify_boss_card(&[tok("Keep Lv35"), tok("Monarch: Enemy"), tok("Scout")], "ymir", 19).is_err());
    }

    #[test]
    fn combinable_capabilities_route_option_a_t1_and_option_b_troops_per_instance() {
        let col239 = make_collective("srv239", "239", "clave-239", true);
        let col397 = make_collective("srv397", "397", "clave-397", true);

        // Instance A: Option A only (Buscar + Iniciar T1 con Nathan Green + Unirse rápido)
        let mut acc_t1 = make_acc("a1", "TOM Jr", Some("srv397"), "clave-397", "397", InstanceRole::Joiner);
        acc_t1.capabilities = InstanceCapabilities {
            buscar_jefes: true,
            iniciar_rally_t1: true,
            iniciar_rally_tropas: false,
            unirse_rapido: true,
            desactivada: false,
            general_t1: "Nathan Green".into(),
            preset_t1: Some(7),
            preset_tropas: None,
            ..Default::default()
        };

        // Instance B: Option B only (Buscar + Iniciar con tropas + Unirse rápido)
        let mut acc_troops = make_acc("a2", "SANMAN CHEFI", Some("srv397"), "clave-397", "397", InstanceRole::Joiner);
        acc_troops.capabilities = InstanceCapabilities {
            buscar_jefes: true,
            iniciar_rally_t1: false,
            iniciar_rally_tropas: true,
            unirse_rapido: true,
            desactivada: false,
            general_t1: String::new(),
            preset_t1: None,
            preset_tropas: Some(3),
            ..Default::default()
        };

        let mut q = CollectiveQueues::default();
        let b_norm = q.enqueue(&col397, "397", "Cerberus", 14, 510, 510, BossSource::VisualScout, "TOM Jr", None, 1000).unwrap();
        let b_high = q.enqueue(&col397, "397", "Ymir", 19, 520, 520, BossSource::VisualScout, "TOM Jr", None, 1001).unwrap();

        // acc_t1 skips Lv14 (leaves Pending for acc_troops!) and claims Lv19 with Option A (1 T1 + Nathan Green + preset 7)
        let (claimed_high, plan_high) = q.claim_next_matching(&col397, &acc_t1, 1005).unwrap();
        assert_eq!(claimed_high.id, b_high.id);
        assert_eq!(plan_high.mode, RallyDispatchMode::HighTierAlliance1Troop);
        assert!(plan_high.one_troop_only);
        assert_eq!(plan_high.general_t1.as_deref(), Some("Nathan Green"));
        assert_eq!(plan_high.preset, 7);

        // acc_troops claims Lv14 with Option B (tropas propias + preset 3)
        let (claimed_norm, plan_norm) = q.claim_next_matching(&col397, &acc_troops, 1006).unwrap();
        assert_eq!(claimed_norm.id, b_norm.id);
        assert_eq!(plan_norm.mode, RallyDispatchMode::NormalTroops);
        assert!(!plan_norm.one_troop_only);
        assert_eq!(plan_norm.preset, 3);

        // Server 239 remains strictly isolated
        assert!(q.claim_next_matching(&col239, &acc_t1, 1007).is_none());
    }

    #[test]
    fn key_generator_staleness_visual_selection_manual_priority_and_adaptive_power() {
        let mut col = make_collective("srv239", "239", "", true);
        col.filtros.nivel_min = 1;
        col.filtros.nivel_max = 21;
        col.seleccion_jefes.seleccion_personalizada = true;
        col.seleccion_jefes.jefes_activos = vec!["ymir".into(), "cerberus".into()];
        col.seleccion_jefes.niveles_activos = vec![5, 7, 19];

        // 1. Key generation produces unique ESB keys and detects staleness if selection/server changes
        let (k1, fp1) = generate_collective_key(&col);
        let (k2, _) = generate_collective_key(&col);
        assert!(k1.starts_with("ESB-239-"));
        assert_ne!(k1, k2);
        col.key = k1;
        col.key_fingerprint = fp1;
        assert!(!is_key_stale(&col));
        col.seleccion_jefes.jefes_activos.push("hydra".into());
        assert!(is_key_stale(&col));

        // Restore selection to ymir + cerberus only -> hydra (unchecked) MUST be rejected!
        col.seleccion_jefes.jefes_activos = vec!["ymir".into(), "cerberus".into()];
        let mut q = CollectiveQueues::default();
        assert!(q.enqueue(&col, "239", "Hydra", 5, 505, 505, BossSource::VisualScout, "TOMAS R3", None, 1000).is_err());
        assert!(q.enqueue(&col, "239", "Ymir", 6, 505, 505, BossSource::VisualScout, "TOMAS R3", None, 1000).is_err());

        // 2. Default priority: highest tier first (19 > 7 > 5)
        let _b5 = q.enqueue(&col, "239", "Cerberus", 5, 510, 510, BossSource::VisualScout, "TOMAS R3", None, 1000).unwrap();
        let _b7 = q.enqueue(&col, "239", "Cerberus", 7, 525, 525, BossSource::VisualScout, "TOMAS R3", None, 1001).unwrap();
        let _b19 = q.enqueue(&col, "239", "Ymir", 19, 540, 540, BossSource::VisualScout, "TOMAS R3", None, 1002).unwrap();
        let ord = q.list_prioritized(&col);
        assert_eq!(ord.iter().map(|b| b.tier).collect::<Vec<_>>(), vec![19, 7, 5]);

        // 3. Manual reorder: move Lv5 above Lv7 -> order becomes 5, 7, 19
        col.seleccion_jefes.prioridad_manual = vec![
            PriorityRule { boss_type: None, tier: Some(5), etiqueta: "Nivel 5".into() },
            PriorityRule { boss_type: None, tier: Some(7), etiqueta: "Nivel 7".into() },
        ];
        let ord2 = q.list_prioritized(&col);
        assert_eq!(ord2.iter().map(|b| b.tier).collect::<Vec<_>>(), vec![5, 7, 19]);

        // 4. Adaptive power: setter with 20M march power can kill Lv5 (~11M + 15% = 12.7M)
        //    but CANNOT kill Lv7 (~35.2M + 15% = 40.5M) -> Lv7 skipped, Lv5 chosen!
        col.seleccion_jefes.prioridad_manual = vec![
            PriorityRule { boss_type: None, tier: Some(7), etiqueta: "Nivel 7".into() },
            PriorityRule { boss_type: None, tier: Some(5), etiqueta: "Nivel 5".into() },
        ];
        let mut setter = make_acc("s1", "TOMAS R3", Some("srv239"), &col.key, "239", InstanceRole::Setter);
        setter.capabilities.iniciar_rally_tropas = true;
        setter.capabilities.iniciar_rally_t1 = true;
        setter.capabilities.poder_marcha_m = 20.0;
        setter.capabilities.poder_presets_m.insert(2, 15.0);
        setter.capabilities.poder_presets_m.insert(1, 20.0);

        let (claimed, skipped) = q.claim_next_prioritized_safe(&col, &setter, &[], 1010);
        let (boss, plan, assess) = claimed.expect("Should skip Lv7 and pick Lv5");
        assert_eq!(boss.tier, 5);
        assert_eq!(plan.preset, 2); // Adaptive: picked smaller 15M preset (>= 12.7M required) over 20M preset!
        assert_eq!(assess.verdict, PowerVerdict::SafeToKill);
        assert!(skipped.iter().any(|s| s.contains("Sin poder suficiente") && (s.contains("Lv7") || s.contains("Nv.7"))));

        // 5. Option A (T1 + Nathan Green) with alliance power unknown -> UncertainAlliancePower!
        let t1_assess = evaluate_boss_power(&col, &setter, &[], "ymir", 19);
        assert_eq!(t1_assess.verdict, PowerVerdict::UncertainAlliancePower);
    }

    #[test]
    fn per_instance_boss_selection_caps_vikings_and_queue_isolation() {
        use crate::models::{BossInstanceRule, InstanceBossSelection, VikingDifficultyRule};

        let catalog = default_boss_catalog();
        // Confirmed caps requested by Tomas (including Cerbero 1-5 confirmed 20-dic-2026!)
        let find_max = |id: &str| catalog.iter().find(|e| e.id == id).unwrap().max_nivel;
        assert_eq!(find_max("lava_turtle"), 7);
        assert_eq!(find_max("ymir"), 7);
        assert_eq!(find_max("cerberus"), 5);
        assert_eq!(find_max("hydra"), 5);
        assert_eq!(find_max("bayard"), 5);
        assert_eq!(find_max("garuda"), 2);
        assert_eq!(find_max("fenrir"), 3);
        assert_eq!(find_max("sphinx"), 8);
        assert_eq!(find_max("pan_ranged"), 7);
        assert_eq!(find_max("viking"), 50);
        assert_eq!(find_max("garmr"), 23);
        assert!(!catalog.iter().any(|e| e.id == "hydra_medium" || e.id == "hydra_legendary"));

        let mut col = make_collective("srv397", "397", "ESB-397-TEST", true);
        col.filtros.nivel_min = 1;
        col.filtros.nivel_max = 23;

        // SANMAN CHEFI: Individual level selection! Tortuga [1,2,3,4,5] (6 and 7 NOT checked!), Cerbero [1..5], Hidra [1..5], Pan Distancia [1..5], Minotauro B9
        let mut sanman = make_acc("a1", "SANMAN CHEFI", Some("srv397"), &col.key, "397", InstanceRole::Setter);
        sanman.capabilities.iniciar_rally_tropas = true;
        sanman.capabilities.poder_marcha_m = 200.0;
        let mut s_rules = HashMap::new();
        s_rules.insert(
            "lava_turtle".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 7, niveles_activos: vec![1, 2, 3, 4, 5], dificultades: HashMap::new() },
        );
        s_rules.insert(
            "cerberus".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 5, niveles_activos: vec![1, 2, 3, 4, 5], dificultades: HashMap::new() },
        );
        s_rules.insert(
            "hydra".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 5, niveles_activos: vec![1, 2, 3, 4], dificultades: HashMap::new() },
        );
        s_rules.insert(
            "pan_ranged".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 7, niveles_activos: vec![1, 2, 3, 4, 5], dificultades: HashMap::new() },
        );
        s_rules.insert(
            "minotaur".into(),
            BossInstanceRule { activo: true, nivel_min: 9, nivel_max: 9, niveles_activos: vec![9], dificultades: HashMap::new() },
        );
        sanman.seleccion_jefes = InstanceBossSelection { personalizada: true, reglas: s_rules, ..Default::default() };

        // TOMAS R3: Ymir/Limir [5,7] + Vikingo (Fácil 1..50 sin tope, Normal 1..30 máx 100M ESB, Difícil desactivado) + Garmr B23
        let mut tomas = make_acc("a2", "TOMAS R3", Some("srv397"), &col.key, "397", InstanceRole::Setter);
        tomas.capabilities.iniciar_rally_tropas = true;
        tomas.capabilities.poder_marcha_m = 300.0;
        let mut t_rules = HashMap::new();
        t_rules.insert(
            "ymir".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 7, niveles_activos: vec![5, 7], dificultades: HashMap::new() },
        );
        let mut v_diffs = HashMap::new();
        v_diffs.insert("facil".into(), VikingDifficultyRule { activo: true, nivel_min: 1, nivel_max: 50, niveles_activos: vec![], poder_min_m: 0, poder_max_m: 0 });
        v_diffs.insert("normal".into(), VikingDifficultyRule { activo: true, nivel_min: 1, nivel_max: 30, niveles_activos: vec![], poder_min_m: 0, poder_max_m: 100 });
        v_diffs.insert("dificil".into(), VikingDifficultyRule { activo: false, nivel_min: 1, nivel_max: 50, niveles_activos: vec![], poder_min_m: 0, poder_max_m: 0 });
        t_rules.insert(
            "viking".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 50, niveles_activos: vec![], dificultades: v_diffs },
        );
        t_rules.insert(
            "garmr".into(),
            BossInstanceRule { activo: true, nivel_min: 23, nivel_max: 23, niveles_activos: vec![23], dificultades: HashMap::new() },
        );
        tomas.seleccion_jefes = InstanceBossSelection { personalizada: true, reglas: t_rules, ..Default::default() };

        // Check SANMAN CHEFI: Tortuga 1-5 OK, Tortuga 6 & 7 REJECTED, Cerbero 5 OK, Pan Distancia 5 OK, Pan Tierra REJECTED, Minotauro B9 OK, Garmr B23 REJECTED
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Tortuga de Lava", 5, None).is_ok());
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Tortuga de Lava", 6, None).unwrap_err().contains("NO está marcado"));
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Cerbero", 5, None).is_ok());
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Hidra", 5, None).unwrap_err().contains("Épica"));
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Pan Distancia", 5, None).is_ok());
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Pan Tierra", 5, None).is_err());
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Minotauro", 9, None).is_ok());
        assert!(check_instance_boss_allowed(&sanman, &col, &catalog, "Garmr", 23, None).is_err());

        // Check TOMAS R3: Ymir/Limir 7 OK, Ymir 6 REJECTED (only [5,7] checked!), Vikingo Fácil 45 OK, Normal 30 OK, Difícil REJECTED, Garmr B23 OK
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Limir", 7, None).is_ok());
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Limir", 6, None).is_err());
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Vikingo", 45, Some("facil")).is_ok());
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Vikingo", 30, Some("normal")).is_ok());
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Vikingo", 35, Some("normal")).is_err());
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Vikingo", 10, Some("dificil")).is_err());
        assert!(check_instance_boss_allowed(&tomas, &col, &catalog, "Garmr", 23, None).is_ok());

        // Queue test: enqueue Ymir Nv.7 + Tortuga Nv.5. SANMAN skips Ymir (leaves Pending!) and takes Tortuga Nv.5;
        // then TOMAS claims the still-Pending Ymir Nv.7!
        let mut q = CollectiveQueues::default();
        let b_ymir = q.enqueue(&col, "397", "Limir", 7, 510, 510, BossSource::VisualScout, "TOM Jr", None, 1000).unwrap();
        let b_tort = q.enqueue(&col, "397", "Tortuga de Lava", 5, 530, 530, BossSource::VisualScout, "TOM Jr", None, 1001).unwrap();

        let (c1, skip1) = q.claim_next_prioritized_safe_with_catalog(&col, &sanman, &[], &catalog, 1010);
        let (boss1, _, _) = c1.expect("SANMAN should claim Tortuga Nv.5");
        assert_eq!(boss1.id, b_tort.id);
        assert!(skip1.iter().any(|s| s.contains("Ymir")));

        let (c2, _) = q.claim_next_prioritized_safe_with_catalog(&col, &tomas, &[], &catalog, 1011);
        let (boss2, _, _) = c2.expect("TOMAS should claim the still-Pending Ymir Nv.7");
        assert_eq!(boss2.id, b_ymir.id);
    }

    #[test]
    fn dual_boss_lists_migration_and_independent_unirse_vs_autosetter() {
        use crate::models::{BossInstanceRule, InstanceBossSelection};

        let catalog = default_boss_catalog();
        let mut col = make_collective("srv239", "239", "ESB-239-DUAL", true);
        col.filtros.nivel_min = 1;
        col.filtros.nivel_max = 23;

        // 1. Safe migration: legacy seleccion_jefes copies to BOTH Lista A (Unirse) and Lista B (Autosetter)
        let mut acc = make_acc("a1", "TOMAS R3", Some("srv239"), &col.key, "239", InstanceRole::Setter);
        let mut legacy_rules = HashMap::new();
        legacy_rules.insert(
            "lava_turtle".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 7, niveles_activos: vec![1, 2, 3, 4, 5], dificultades: HashMap::new() },
        );
        acc.seleccion_jefes = InstanceBossSelection { personalizada: true, reglas: legacy_rules, ..Default::default() };
        assert!(acc.migrate_boss_lists());
        assert!(acc.listas_jefes_migradas);
        assert!(check_instance_boss_allowed_for_list(&acc, &col, &catalog, BossListKind::Unirse, "Tortuga de Lava", 5, None).is_ok());
        assert!(check_instance_boss_allowed_for_list(&acc, &col, &catalog, BossListKind::Autosetter, "Tortuga de Lava", 5, None).is_ok());

        // 2. Evolve Lista A (Unirse) independently from Lista B (Autosetter):
        //    Unirse allows Tortuga [1..7] + Ymir [7]; Autosetter ONLY allows Cerbero [1..5]!
        acc.boss_selection_mut(BossListKind::Unirse).reglas.insert(
            "ymir".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 7, niveles_activos: vec![7], dificultades: HashMap::new() },
        );
        let mut setter_only = HashMap::new();
        setter_only.insert(
            "cerberus".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 5, niveles_activos: vec![1, 2, 3, 4, 5], dificultades: HashMap::new() },
        );
        *acc.boss_selection_mut(BossListKind::Autosetter) = InstanceBossSelection { personalizada: true, reglas: setter_only, ..Default::default() };

        // Lista A accepts Ymir 7 and Tortuga 5, rejects Cerbero 5
        assert!(check_instance_boss_allowed_for_list(&acc, &col, &catalog, BossListKind::Unirse, "Ymir", 7, None).is_ok());
        assert!(check_instance_boss_allowed_for_list(&acc, &col, &catalog, BossListKind::Unirse, "Cerbero", 5, None).unwrap_err().contains("[Lista Unirse]"));
        // Lista B accepts Cerbero 5, rejects Ymir 7 and Tortuga 5
        assert!(check_instance_boss_allowed_for_list(&acc, &col, &catalog, BossListKind::Autosetter, "Cerbero", 5, None).is_ok());
        assert!(check_instance_boss_allowed_for_list(&acc, &col, &catalog, BossListKind::Autosetter, "Ymir", 7, None).unwrap_err().contains("[Lista Matar en rallies]"));

        // Adaptive power: setter (10M) needs farm joiner (15M) to kill Cerbero Lv5 (~11M+15%=12.7M).
        // Farm's Lista A allows Cerbero 5 (even though Farm's Lista B is empty!) -> joiner power counts!
        acc.capabilities.iniciar_rally_tropas = true;
        acc.capabilities.poder_marcha_m = 10.0;
        let mut farm = make_acc("f1", "LINK 66", Some("srv239"), &col.key, "239", InstanceRole::Joiner);
        farm.capabilities.unirse_rapido = true;
        farm.capabilities.poder_marcha_m = 15.0;
        let mut farm_unirse = HashMap::new();
        farm_unirse.insert(
            "cerberus".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 5, niveles_activos: vec![5], dificultades: HashMap::new() },
        );
        *farm.boss_selection_mut(BossListKind::Unirse) = InstanceBossSelection { personalizada: true, reglas: farm_unirse, ..Default::default() };
        *farm.boss_selection_mut(BossListKind::Autosetter) = InstanceBossSelection { personalizada: true, reglas: HashMap::new(), ..Default::default() };

        let assess = evaluate_boss_power_for_instance(&col, &acc, &[&farm], &catalog, "cerberus", 5, None);
        assert_eq!(assess.verdict, PowerVerdict::SafeToKill);
        assert!(assess.available_power_m >= 24.9);
    }

    #[test]
    fn kill_rally_troops_rule_integrates_with_adaptive_power_and_blocks_unsafe_marches() {
        use crate::models::{BossInstanceRule, InstanceBossSelection, KillRallyTroopRule};

        let catalog = default_boss_catalog();
        let mut col = make_collective("srv239", "239", "KEY-239", true);
        col.margen_seguridad_pct = 15.0;
        col.filtros.nivel_min = 1;
        col.filtros.nivel_max = 23;

        let mut acc = make_acc("s1", "SNDMAN TOM", Some("srv239"), &col.key, "239", InstanceRole::Setter);
        acc.capabilities.iniciar_rally_tropas = true;
        acc.capabilities.poder_marcha_m = 500.0; // Aunque la cuenta tenga 500M global, debe respetar las tropas configuradas para este jefe!
        let mut rules = HashMap::new();
        rules.insert(
            "ymir".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 7, niveles_activos: vec![3, 4, 5, 6, 7], dificultades: HashMap::new() },
        );
        rules.insert(
            "cerberus".into(),
            BossInstanceRule { activo: true, nivel_min: 1, nivel_max: 5, niveles_activos: vec![3, 4, 5], dificultades: HashMap::new() },
        );
        *acc.boss_selection_mut(BossListKind::Autosetter) = InstanceBossSelection { personalizada: true, reglas: rules, ..Default::default() };

        // 1) Tropas insuficientes para Ymir Nv.7 (~50M + 15% = 57.5M): 100.000 T12 caballos (~5.8M) -> DEBE BLOQUEAR!
        let mut weak_rule = KillRallyTroopRule {
            activo: true,
            caballos: 100_000,
            nivel_caballos: 12,
            arqueros: 50_000,
            nivel_arqueros: 11,
            tierra: 0,
            nivel_tierra: 10,
            poder_estimado_m: None,
            general_principal: "Martinus".into(),
            general_asistente: "Roland".into(),
        };
        weak_rule.sanitize();
        acc.tareas.boss_hunt.tropas_matar.insert("ymir".into(), weak_rule);

        let unsafe_assess = evaluate_boss_power_for_instance(&col, &acc, &[], &catalog, "ymir", 7, None);
        assert_eq!(unsafe_assess.verdict, PowerVerdict::InsufficientPower);
        assert!(unsafe_assess.plan.is_none());
        assert!(unsafe_assess.motivo.contains("NO se manda marcha"));
        assert!(unsafe_assess.motivo.contains("Caballos (Montada) T12"));

        // 2) Regla de grupo para Evento Rotativo con tropas suficientes para Cerbero Nv.5 (~11M + 15% = 12.7M)
        let mut group_rule = KillRallyTroopRule {
            activo: true,
            caballos: 300_000,
            nivel_caballos: 14, // 28.5M
            arqueros: 100_000,
            nivel_arqueros: 13, // 7.5M
            tierra: 50_000,
            nivel_tierra: 12,   // 2.9M -> total 38.9M
            poder_estimado_m: None,
            general_principal: "Martinus".into(),
            general_asistente: "".into(),
        };
        group_rule.sanitize();
        acc.tareas.boss_hunt.tropas_matar.insert("grupo:evento_rotativo".into(), group_rule);

        let safe_assess = evaluate_boss_power_for_instance(&col, &acc, &[], &catalog, "cerberus", 5, None);
        assert_eq!(safe_assess.verdict, PowerVerdict::SafeToKill);
        assert!(safe_assess.plan.is_some());
        assert!(safe_assess.motivo.contains("grupo:evento_rotativo"));
        assert!(safe_assess.available_power_m >= 38.0);
    }

    #[test]
    fn black_market_defaults_disabled_and_preset_preserves_identity_collective_keys_and_bubble() {
        use crate::models::{BossSelectionPreset, KillRallyTroopRule, MarketTask, PresetApplyScope};

        let mut market = MarketTask::default();
        assert!(!market.activa);
        assert!(!market.compras_activas);
        assert!(market.solo_con_recursos);
        assert!(!market.puede_ejecutar_compras());
        assert!(market.articulos_marcados().is_empty());

        // Incluso si activa legado es true, sin compras_activas ni artículos marcados NO puede comprar
        market.activa = true;
        assert!(!market.puede_ejecutar_compras());
        market.compras_activas = true;
        assert!(!market.puede_ejecutar_compras());
        market.articulos.insert("madera_rss".into(), true);
        assert!(market.puede_ejecutar_compras());
        assert!(market.puede_comprar_articulo("madera_rss"));
        assert!(!market.puede_comprar_articulo("estamina"));

        // Preset capture + apply preserves identity, collectives, keys, and bubble
        let mut src = make_acc("bs_5585", "SNDMAN TOM", Some("srv239"), "KEY-239", "239", InstanceRole::Joiner);
        src.tareas.rally.preset = 5;
        src.tareas.rally.por_vuelta = 6;
        src.tareas.mercado = MarketTask::default();
        src.tareas.mercado.articulos.insert("comida_rss".into(), true);
        src.tareas.boss_hunt.tropas_matar.insert(
            "ymir".into(),
            KillRallyTroopRule { caballos: 500_000, nivel_caballos: 14, ..Default::default() },
        );

        let preset = BossSelectionPreset::capture_from_account(
            &src,
            src.seleccion_jefes_unirse.clone(),
            src.seleccion_jefes_setter.clone(),
        );

        let mut dst = make_acc("bs_5575", "SANMAN CHEFI", Some("srv397"), "KEY-397", "397", InstanceRole::Joiner);
        dst.puerto = 5575;
        dst.tareas.escudo.tipo = "24h".into();
        dst.tareas.escudo.horas_antes = 4.0;

        let copied = preset.apply_to_account(&mut dst, PresetApplyScope::full_profile());
        assert!(copied.len() >= 5);
        // Copied fields match
        assert_eq!(dst.tareas.rally.preset, 5);
        assert_eq!(dst.tareas.rally.por_vuelta, 6);
        assert_eq!(dst.tareas.boss_hunt.tropas_matar.get("ymir").unwrap().caballos, 500_000);
        assert_eq!(dst.tareas.mercado.articulos.get("comida_rss"), Some(&true));
        assert!(!dst.tareas.mercado.compras_activas);
        assert!(!dst.tareas.mercado.activa);
        assert!(!dst.perfil_actualizado_en.is_empty());
        // Protected fields untouched
        assert_eq!(dst.id, "bs_5575");
        assert_eq!(dst.nombre, "SANMAN CHEFI");
        assert_eq!(dst.puerto, 5575);
        assert_eq!(dst.collective_id.as_deref(), Some("srv397"));
        assert_eq!(dst.collective_key, "KEY-397");
        assert_eq!(dst.server_id, "397");
        assert_eq!(dst.tareas.escudo.tipo, "24h");
        assert_eq!(dst.tareas.escudo.horas_antes, 4.0);
    }

    #[test]
    fn hydra_and_variant_bosses_migration_and_entity_finder() {
        use crate::models::{
            default_entity_catalog, migrate_boss_catalog, migrate_boss_selection_variants,
            BossInstanceRule, InstanceBossSelection,
        };

        // 1) Catalog has single Hydra with 5 real variants, plus Cerberus, Bayard, Garuda variants
        let catalog = default_boss_catalog();
        assert_eq!(catalog.len(), 45);
        let hydra = catalog.iter().find(|e| e.id == "hydra").unwrap();
        assert_eq!(hydra.nombre_es, "Hidra");
        assert_eq!(hydra.max_nivel, 5);
        assert_eq!(
            hydra.variantes_etiquetas,
            vec!["Júnior", "Mediana", "Senior", "Legendaria", "Épica"]
        );
        let cerb = catalog.iter().find(|e| e.id == "cerberus").unwrap();
        assert_eq!(cerb.variantes_etiquetas, vec!["Júnior", "Mediano", "Senior", "Legendario", "Épico"]);
        let bay = catalog.iter().find(|e| e.id == "bayard").unwrap();
        assert_eq!(bay.nombre_es, "Caballero Bayard");
        assert_eq!(bay.variantes_etiquetas, vec!["Júnior", "Senior", "Excelente", "Legendario", "Épico"]);
        let gar = catalog.iter().find(|e| e.id == "garuda").unwrap();
        assert_eq!(gar.max_nivel, 2);
        assert_eq!(gar.variantes_etiquetas, vec!["Júnior", "Senior"]);

        // 2) Entity finder catalog contains all requested real entities
        let entities = default_entity_catalog();
        for required_id in [
            "santa_claus",
            "lucky_bunny",
            "ferris_wheel",
            "fire_spirit",
            "mysterious_witch",
            "ares_statue",
        ] {
            assert!(
                entities.iter().any(|e| e.id == required_id),
                "Missing entity {required_id}"
            );
        }

        // 3) Legacy Hydra markings (hydra [3,4,5,6] + hydra_medium [6] + hydra_legendary [6]) migrate cleanly to [3,4,5]
        let mut sel = InstanceBossSelection {
            personalizada: true,
            reglas: HashMap::new(),
            entidades: HashMap::new(),
        };
        sel.reglas.insert(
            "hydra".into(),
            BossInstanceRule {
                activo: true,
                nivel_min: 3,
                nivel_max: 6,
                niveles_activos: vec![3, 4, 5, 6],
                dificultades: HashMap::new(),
            },
        );
        sel.reglas.insert(
            "hydra_medium".into(),
            BossInstanceRule {
                activo: true,
                nivel_min: 6,
                nivel_max: 6,
                niveles_activos: vec![6],
                dificultades: HashMap::new(),
            },
        );
        sel.reglas.insert(
            "hydra_legendary".into(),
            BossInstanceRule {
                activo: true,
                nivel_min: 6,
                nivel_max: 6,
                niveles_activos: vec![6],
                dificultades: HashMap::new(),
            },
        );
        sel.entidades.insert("ares_statue".into(), true);
        sel.entidades.insert("fire_spirit".into(), true);

        assert!(migrate_boss_selection_variants(&mut sel));
        assert!(!sel.reglas.contains_key("hydra_medium"));
        assert!(!sel.reglas.contains_key("hydra_legendary"));
        let hr = sel.reglas.get("hydra").unwrap();
        assert!(hr.activo);
        assert_eq!(hr.niveles_activos, vec![3, 4, 5]); // Senior, Legendaria, Épica
        assert_eq!(count_entity_selection_stats(&sel, &entities), 2);
        let summary = summarize_boss_selection_es(&sel, &catalog);
        assert!(summary.contains("Hidra [Senior, Legendaria, Épica]"));
        assert!(summary.contains("Entidades (2)"));

        // 4) Variant text recognition without numeric level (e.g. "Epic Hydra", "Hidra Senior", "Junior Hydra")
        let mut col = make_collective("srv239", "239", "K", true);
        col.filtros.nivel_min = 1;
        col.filtros.nivel_max = 23;
        let mut acc = make_acc("a1", "SNDMAN TOM", Some("srv239"), "K", "239", InstanceRole::Joiner);
        acc.seleccion_jefes_unirse = sel;
        acc.listas_jefes_migradas = true;
        assert_eq!(
            check_target_text(&acc, &col, &catalog, BossListKind::Unirse, "Epic Hydra").unwrap(),
            5
        );
        assert_eq!(
            check_target_text(&acc, &col, &catalog, BossListKind::Unirse, "Hidra Senior").unwrap(),
            3
        );
        assert!(
            check_target_text(&acc, &col, &catalog, BossListKind::Unirse, "Junior Hydra").is_err()
        );

        // 5) Legacy catalog migration removes hydra_medium/hydra_legendary and upgrades Hydra
        let mut legacy_cat = catalog.clone();
        let mut dup = hydra.clone();
        dup.id = "hydra_medium".into();
        dup.variantes_etiquetas.clear();
        dup.max_nivel = 6;
        legacy_cat.push(dup);
        assert!(migrate_boss_catalog(&mut legacy_cat));
        assert!(!legacy_cat.iter().any(|e| e.id == "hydra_medium"));
    }
}
