//! Async multi-account Tokio engine with native ADB TCP capture, Pandora Games task parity,
//! Role Profiles, SvS guard, and Boss Hunter / Rally Setter near the alliance hive.

use crate::collectives::{CollectiveConfig, CollectiveQueues};
use crate::i18n::{self, OcrToken};
use crate::models::*;
use crate::ocr_worker::OcrWorker;
use crate::scale_ui;
use crate::vikings::Notices;
use anyhow::Result;
use chrono::Local;
use murderbot_adb::{AdbClient, RawFrame};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{Mutex, OwnedMutexGuard, RwLock};
use tokio::time::{sleep, Duration};

static RNG_STATE: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

fn rand_u64() -> u64 {
    let mut x = RNG_STATE.load(Ordering::Relaxed);
    if x == 0x9E37_79B9_7F4A_7C15 {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(42);
        x ^= seed;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    RNG_STATE.store(x, Ordering::Relaxed);
    x
}

/// Center-biased random integer in [lo, hi] (average of 3 uniform draws -> human bell curve).
pub fn human_range(lo: i32, hi: i32) -> i32 {
    if lo >= hi {
        return lo;
    }
    let span = (hi - lo + 1) as u64;
    let s: i64 = (0..3).map(|_| lo as i64 + (rand_u64() % span) as i64).sum();
    (s / 3) as i32
}

/// Humanized tap: center-biased +/-6px jitter + variable press duration (45..135ms) + human pause.
pub async fn human_tap(cli: &AdbClient, x: i32, y: i32, pause_lo_ms: i32, pause_hi_ms: i32) {
    let jx = (x + human_range(-6, 6)).max(1);
    let jy = (y + human_range(-6, 6)).max(1);
    let dur = human_range(45, 135) as u32;
    let _ = cli.swipe(jx, jy, jx, jy, dur).await;
    let wait = human_range(pause_lo_ms, pause_hi_ms).max(150) as u64;
    sleep(Duration::from_millis(wait)).await;
}

const EVONY_PKG_DEFAULT: &str = "com.topgamesinc.evony";
// RECONSTRUIDO: was private; `rally_manual.rs:2204` reads it as
// `crate::engine::BACK_ARROW_REF` (same E0603 as PRESET_SLOTS_REF below).
pub(crate) const BACK_ARROW_REF: (i32, i32) = (80, 72);
const EXIT_CANCEL_REF: (i32, i32) = (360, 1134);
const POPUP_TOP_X_REF: (i32, i32) = (1016, 48);
const MODAL_CLOSE_X_REF: (i32, i32) = (955, 405);
const CITY_GLOBE_REF: (i32, i32) = (994, 1790);
const MARCH_BTN_REF: (i32, i32) = (810, 1830);
// Strictly above the bottom Auto-Join bar (y ~ 1750..1880) so Auto-Join is never scanned as Join
const RALLY_STRIP_REF: (i32, i32, i32, i32) = (740, 200, 1080, 1650);
const MARCH_SETUP_BOX_REF: (i32, i32, i32, i32) = (0, 1320, 1080, 1920);

// RECONSTRUIDO: was private; `rally_manual.rs:1486` reads it as
// `crate::engine::PRESET_SLOTS_REF`. `tasks.rs` keeps its own private copy.
pub(crate) const PRESET_SLOTS_REF: &[(i32, i32)] = &[
    (100, 1700),
    (210, 1700),
    (320, 1700),
    (430, 1700),
    (540, 1700),
    (650, 1700),
    (760, 1700),
    (870, 1700),
];

pub struct EngineState {
    pub history:crate::operations::History,
    pub tracker:crate::rally_manual::RallyDurationTracker,
    pub config: GlobalConfig,
    pub accounts: HashMap<String, AccountConfig>,
    pub runtime: HashMap<String, AccountRuntime>,
    pub shots_jpeg: HashMap<u16, Vec<u8>>,
    pub raw_frames: HashMap<u16, RawFrame>,
    pub logs: VecDeque<LogEntry>,
    pub started_at: i64,
    pub last_task_ts: HashMap<(String, String), i64>,
    pub pidof_cache: HashMap<String, (i64, bool)>,
    // RECONSTRUIDO: fields the intact files read from the shared state.
    // `collectives` is read by `vikings.rs` (`validate_membership`) and
    // `supervisor.rs`; `queues` + `viking_notices` by `vikings.rs`.
    // They are populated by the panel/web layer, not by the engine.
    pub collectives: HashMap<String, CollectiveConfig>,
    pub queues: CollectiveQueues,
    pub dry_queues: CollectiveQueues,
    pub entities: crate::entities::Inbox,
    pub viking_notices: Notices,
    // RECONSTRUIDO: per-account async locks for `lock_device` below
    // (`supervisor.rs:230` holds the guard while recovering a player,
    // so two recoveries for the same account cannot run at once).
    pub device_locks: HashMap<String, Arc<Mutex<()>>>,
    // RECONSTRUIDO (pass 3): perfil preestablecido de jefes guardado
    // desde el panel (`murderbot-web` main.rs:518,1930,1964,2063).
    pub seleccion_jefes_preestablecida: Option<BossSelectionPreset>,
}

#[derive(Clone)]
pub struct BotEngine {
    pub state: Arc<RwLock<EngineState>>,
    pub ocr: OcrWorker,
    pub store_path: PathBuf,
    pub collective_keys_path: PathBuf,
    pub templates_dir: PathBuf,
}

impl BotEngine {
    pub fn new(
        store_path: PathBuf,
        templates_dir: PathBuf,
        ocr: OcrWorker,
        pandora_import_path: Option<&Path>,
    ) -> Self {
        Self::new_with_keys_path(
            store_path,
            crate::collective_keys::default_collective_keys_path(),
            templates_dir,
            ocr,
            pandora_import_path,
        )
    }

    pub fn new_with_keys_path(
        store_path: PathBuf,
        collective_keys_path: PathBuf,
        templates_dir: PathBuf,
        ocr: OcrWorker,
        pandora_import_path: Option<&Path>,
    ) -> Self {
        let _ = std::fs::create_dir_all(&templates_dir);
        let mut state = EngineState {
            history:Default::default(),tracker:Default::default(),
            config: GlobalConfig::default(),
            accounts: HashMap::new(),
            runtime: HashMap::new(),
            shots_jpeg: HashMap::new(),
            raw_frames: HashMap::new(),
            logs: VecDeque::with_capacity(200),
            started_at: Local::now().timestamp(),
            last_task_ts: HashMap::new(),
            pidof_cache: HashMap::new(),
            // RECONSTRUIDO: see the EngineState fields above.
            collectives: HashMap::new(),
            queues: CollectiveQueues::default(),
            dry_queues: CollectiveQueues::default(),
            entities: Default::default(),
            viking_notices: Notices::default(),
            device_locks: HashMap::new(),
            seleccion_jefes_preestablecida: None,
        };

        // 1) Load persisted Rust store if present
        let mut raw_store_text: Option<String> = None;
        if let Ok(text) = std::fs::read_to_string(&store_path) {
            if let Ok(saved) = serde_json::from_str::<PersistedStore>(&text) {
                state.config = saved.config;
                state.seleccion_jefes_preestablecida =
                    saved.seleccion_jefes_preestablecida;
                for mut col in saved.colectivos {
                    col.sanitize();
                    if !col.id.trim().is_empty() {
                        state.collectives.insert(col.id.clone(), col);
                    }
                }
                for mut acc in saved.instancias {
                    acc.corriendo = false;
                    state.accounts.insert(acc.id.clone(), acc);
                }
                raw_store_text = Some(text);
            }
        }

        // 1b) Load or safely migrate collective keys to `%LOCALAPPDATA%\AristaBot\collective-keys.json`
        // BEFORE any BlueStacks auto-discovery so stripping inline keys leaves accounts_rust.json intact.
        let key_sync = crate::collective_keys::load_or_migrate_collective_keys(
            &store_path,
            raw_store_text.as_deref(),
            &collective_keys_path,
            &mut state.collectives,
            &mut state.accounts,
        );
        let now_hms = Local::now().format("%H:%M:%S").to_string();
        match key_sync {
            crate::collective_keys::KeySyncOutcome::LoadedFromExternal {
                collectives,
                instances,
            } => {
                state.logs.push_front(LogEntry {
                    hora: now_hms,
                    cuenta: "COLECTIVOS".into(),
                    msg: format!(
                        "✔ Claves de colectivo cargadas desde {} ({collectives} colectivos, {instances} instancias)",
                        collective_keys_path.display()
                    ),
                });
            }
            crate::collective_keys::KeySyncOutcome::MigratedAndStripped {
                collectives,
                instances,
            } => {
                state.logs.push_front(LogEntry {
                    hora: now_hms,
                    cuenta: "COLECTIVOS".into(),
                    msg: format!(
                        "✔ Claves de colectivo migradas y verificadas en {} ({collectives} colectivos, {instances} instancias); retiradas de accounts_rust.json",
                        collective_keys_path.display()
                    ),
                });
            }
            crate::collective_keys::KeySyncOutcome::FallbackKeptInline(reason) => {
                state.logs.push_front(LogEntry {
                    hora: now_hms,
                    cuenta: "COLECTIVOS".into(),
                    msg: format!("⚠ {reason}"),
                });
            }
            crate::collective_keys::KeySyncOutcome::NoKeysPresent => {}
        }

        // 2) Auto-discover BlueStacks instances
        let bs_insts = if std::env::var_os("ARISTA_STORE_ONLY").is_some(){Vec::new()}else{murderbot_adb::discover_bluestacks(None, true)};
        for (idx, inst) in bs_insts.iter().enumerate() {
            if !inst.online && !state.accounts.values().any(|a| a.puerto == inst.adb_port) {
                continue;
            }
            if let Some(existing) = state.accounts.values_mut().find(|a| a.puerto == inst.adb_port) {
                existing.nombre = inst.display_name.clone();
                existing.width = inst.width;
                existing.height = inst.height;
                continue;
            }
            let id = format!("bs_{}", inst.adb_port);
            let mut acc = AccountConfig {
                id: id.clone(),
                nombre: inst.display_name.clone(),
                device: inst.device(),
                puerto: inst.adb_port,
                rol: RoleProfile::Farm,
                evony_pkg: EVONY_PKG_DEFAULT.into(),
                width: inst.width,
                height: inst.height,
                modo: "rally".into(),
                corriendo: false,
                tareas: AccountTasks::default(),
                // RECONSTRUIDO: the 10 fields added by the reconstructed
                // models.rs (rally_role, capabilities, collective_id/key,
                // server_id, boss selections, migration flags) take their
                // defaults here; `apply_role_preset` below then adjusts
                // the role-dependent ones.
                ..Default::default()
            };
            let lower = inst.display_name.to_lowercase();
            if idx == 0 {
                acc.apply_role_preset(RoleProfile::Main);
            } else if lower.contains("sanman chefi") {
                acc.apply_role_preset(RoleProfile::RallySetter);
            } else if lower.contains("sndman tom") {
                acc.apply_role_preset(RoleProfile::Trainer);
            } else {
                acc.apply_role_preset(RoleProfile::Farm);
            }
            state.accounts.insert(id, acc);
        }

        // 3) Import user's Pandora Games settings if Rust store didn't exist yet
        if !store_path.is_file() {
            if let Some(p_path) = pandora_import_path {
                Self::import_pandora_json(&mut state, p_path);
            }
        }

        for acc in state.accounts.values() {
            state.runtime.entry(acc.id.clone()).or_insert_with(|| AccountRuntime {
                online: murderbot_adb::is_port_open(acc.puerto),
                estado: "Detenido".into(),
                screen: "sin_captura".into(),
                resolution: format!("{}x{}", acc.width, acc.height),
                shield: "—".into(),
                last_action: "Listo (motor Rust)".into(),
                updated_at: Local::now().format("%H:%M:%S").to_string(),
                ..Default::default()
            });
        }

        state.history.restore(&mut state.runtime,&store_path);
        let eng = Self {
            state: Arc::new(RwLock::new(state)),
            ocr,
            store_path,
            collective_keys_path,
            templates_dir,
        };
        eng
    }

    fn import_pandora_json(state: &mut EngineState, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else { return };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        if let Some(cfg) = val.get("config") {
            if let Some(iv) = cfg.get("intervalo_segundos").and_then(|v| v.as_u64()) {
                state.config.intervalo_segundos = iv;
            }
            if let Some(svs) = cfg.get("svs").and_then(|v| v.as_bool()) {
                state.config.svs = svs;
            }
            if let Some(lang) = cfg.get("idioma_juego").and_then(|v| v.as_str()) {
                state.config.idioma_juego = lang.into();
            }
        }
        if let Some(arr) = val.get("instancias").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(port) = item.get("puerto").and_then(|v| v.as_u64()) else { continue };
                let Some(acc) = state.accounts.values_mut().find(|a| a.puerto == port as u16) else { continue };
                if let Some(t) = item.get("tareas") {
                    if let Some(esc) = t.get("escudo") {
                        acc.tareas.escudo.activa = esc.get("activa").and_then(|v| v.as_bool()).unwrap_or(true);
                        if let Some(tp) = esc.get("tipo").and_then(|v| v.as_str()) {
                            acc.tareas.escudo.tipo = tp.into();
                        }
                        if let Some(ha) = esc.get("horas_antes").and_then(|v| v.as_f64()) {
                            acc.tareas.escudo.horas_antes = ha;
                        }
                        if let Some(mg) = esc.get("max_gemas").and_then(|v| v.as_u64()) {
                            acc.tareas.escudo.max_gemas = mg as u32;
                        }
                    }
                    if let Some(est) = t.get("estamina") {
                        acc.tareas.estamina.activa = est.get("activa").and_then(|v| v.as_bool()).unwrap_or(true);
                        if let Some(mp) = est.get("minimo_pct").and_then(|v| v.as_u64()) {
                            acc.tareas.estamina.minimo_pct = mp as u8;
                        }
                    }
                    if let Some(ral) = t.get("rally") {
                        acc.tareas.rally.activa = ral.get("activa").and_then(|v| v.as_bool()).unwrap_or(true);
                        if let Some(pv) = ral.get("por_vuelta").and_then(|v| v.as_u64()) {
                            acc.tareas.rally.por_vuelta = pv as u8;
                        }
                    }
                    if let Some(ent) = t.get("entrenar") {
                        acc.tareas.entrenar.activa = ent.get("activa").and_then(|v| v.as_bool()).unwrap_or(false);
                    }
                }
            }
        }
    }

    pub fn error_log_path(&self) -> PathBuf {
        self.store_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("arista-errors.log")
    }

    // RECONSTRUIDO: era privada; `murderbot-web` (main.rs:445,476) la
    // llama como `BotEngine::is_error_or_warn` (E0624).
    pub fn is_error_or_warn(msg: &str) -> bool {
        if msg.contains('❌') || msg.contains('⚠') {
            return true;
        }
        let low = msg.to_lowercase();
        low.contains("error")
            || low.contains("fail")
            || low.contains("panic")
            || low.contains("timeout")
            || low.contains("desconect")
            || low.contains("no se pudo")
    }

    /// RECONSTRUIDO: per-account async lock. `supervisor.rs:230` holds
    /// the returned guard for the whole player-recovery, so two
    /// recoveries (or a recovery racing another device operation that
    /// takes the same lock) for one account cannot overlap.
    pub async fn lock_device(&self, account_id: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut st = self.state.write().await;
            st.device_locks
                .entry(account_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    pub async fn log(&self, cuenta: &str, msg: impl Into<String>) {
        let msg = msg.into();
        let now = Local::now();
        {
            let mut st = self.state.write().await;
            st.logs.push_front(LogEntry {
                hora: now.format("%H:%M:%S").to_string(),
                cuenta: cuenta.to_string(),
                msg: msg.clone(),
            });
            while st.logs.len() > 300 {
                st.logs.pop_back();
            }
        }
        if Self::is_error_or_warn(&msg) {
            let line = format!("[{}] [{}] {}\n", now.format("%Y-%m-%d %H:%M:%S"), cuenta, msg);
            if let Ok(mut f) = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.error_log_path())
                .await
            {
                use tokio::io::AsyncWriteExt;
                let _ = f.write_all(line.as_bytes()).await;
            }
        }
    }

    pub async fn save_store(&self) {
        if let Err(e) = self.persist_store().await {
            self.log(
                "SISTEMA",
                format!("⚠ No se pudo guardar configuración/claves locales en disco: {e}"),
            )
            .await;
        }
    }

    pub async fn persist_store(&self) -> anyhow::Result<()> {
        let (mut payload, keys_store) = {
            let st = self.state.read().await;
            let mut list: Vec<AccountConfig> = st.accounts.values().cloned().collect();
            list.sort_by_key(|a| a.puerto);
            let mut cols: Vec<CollectiveConfig> = st.collectives.values().cloned().collect();
            cols.sort_by(|a, b| a.id.cmp(&b.id));
            let keys = crate::collective_keys::CollectiveKeysStore::from_maps(
                &st.collectives,
                &st.accounts,
            );
            let store = PersistedStore {
                config: st.config.clone(),
                instancias: list,
                colectivos: cols,
                seleccion_jefes_preestablecida: st
                    .seleccion_jefes_preestablecida
                    .clone(),
            };
            (store, keys)
        };

        let should_write_keys =
            !keys_store.is_empty() || self.collective_keys_path.is_file();
        if should_write_keys {
            crate::collective_keys::save_collective_keys_verified(
                &self.collective_keys_path,
                &keys_store,
            )?;
        }

        // Only after collective-keys.json is written and verified, strip keys from accounts_rust.json.
        for col in &mut payload.colectivos {
            col.key.clear();
        }
        for acc in &mut payload.instancias {
            acc.collective_key.clear();
        }

        let json = serde_json::to_string_pretty(&payload)?;
        crate::collective_keys::write_file_atomic(&self.store_path, json.as_bytes())?;
        Ok(())
    }

    /// Passive in simulation and on paused accounts. Only active real
    /// accounts can open the buff page from a confirmed city.
    pub async fn scan_shield(&self, id: &str) -> bool {
        let _guard = self.lock_device(id).await;
        let Ok((frame, tokens)) = self.probe_account(id).await else {return false};
        let acc = {
            let st = self.state.read().await;
            let Some(a)=st.accounts.get(id) else {return false};
            if !st.runtime.get(id).is_some_and(|r| r.evony_up && !r.desconectada) {return false;}
            a.clone()
        };
        if i18n::extract_shield(&tokens).is_some() {return true;}
        let cli = AdbClient::new(&acc.device);
        let low=i18n::join_tokens(&tokens);
        if i18n::has_any(&low,"city_buff") {
            if let Ok(full)=self.ocr.read_raw(&frame,None).await {
                if let Some(value)=i18n::extract_shield(&full) {
                    let Some(hours)=i18n::parse_shield_hours(&value) else {return false};
                    if let Some(rt)=self.state.write().await.runtime.get_mut(id) {
                        rt.shield=value;
                        rt.shield_hours=Some(hours);
                        rt.shield_until=Some(Local::now().timestamp()+(hours*3600.).round() as i64);
                    }
                    return true;
                }
            }
            return false;
        }
        if !acc.corriendo || !acc.tareas.escudo.activa || !i18n::is_city(&tokens)
            || i18n::has_any(&low,"sale_popup") || i18n::has_any(&low,"truce_agreement")
            || self.state.read().await.config.dry_run {return false;}
        if !cli.shell("dumpsys window windows | grep mCurrentFocus").await.is_ok_and(|s|s.contains("com.topgamesinc.evony/")) {return false;}
        {
            let st=self.state.read().await;
            if st.config.dry_run || !st.accounts.get(id).is_some_and(|a|a.corriendo && a.tareas.escudo.activa) {return false;}
        }
        let (x,y)=scale_ui::scale_pt(crate::tasks::CITY_BUFF_ICON_REF,(frame.width,frame.height));
        if cli.tap(x,y).await.is_err() {return false;}
        sleep(Duration::from_millis(1100)).await;
        let Ok((_,page))=self.probe_account(id).await else {return false};
        if !i18n::has_any(&i18n::join_tokens(&page),"city_buff") {return false;}
        let verified=i18n::extract_shield(&page).is_some();
        if cli.shell("dumpsys window windows | grep mCurrentFocus").await.is_ok_and(|s|s.contains("com.topgamesinc.evony/")) {
            let _=cli.back().await;
        }
        verified
    }

    /// RECONSTRUIDO (pass 3, engine-spec §3): emergencia de burbuja.
    /// Lo usa `murderbot-web` POST /api/emergencia/burbuja/:id
    /// (main.rs:812). El texto del error es parte del contrato: "Cuenta
    /// no encontrada" -> 404, "DRY-RUN" -> 409, resto -> 502.
    /// Reutiliza `tasks::run_shield_renew` (flujo Truce Agreement, con
    /// límite de gemas de `escudo.max_gemas`). En Dry Run no pulsa nada.
    pub async fn reactivate_shield(&self, id: &str) -> anyhow::Result<String> {
        let acc = {
            let st = self.state.read().await;
            st.accounts
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Cuenta no encontrada: {id}"))?
        };
        if self.state.read().await.config.dry_run {
            anyhow::bail!("DRY-RUN: la reactivación de burbuja no pulsa nada en simulación");
        }
        // Si la burbuja todavía está por encima del umbral, no hay nada
        // que hacer (run_shield_renew devolvería false en ese caso).
        if let Some(hours) = self
            .state
            .read()
            .await
            .runtime
            .get(id)
            .and_then(|rt| rt.shield_hours)
        {
            if hours >= acc.tareas.escudo.horas_antes {
                return Ok(format!(
                    "✔ Burbuja todavía activa ({:.1}h) en {}",
                    hours, acc.nombre
                ));
            }
        }
        let _guard = self.lock_device(id).await;
        let cli = AdbClient::new(&acc.device);
        if crate::tasks::run_shield_renew(self, &acc, &cli).await {
            Ok(format!(
                "✔ Escudo {} aplicado en {}",
                acc.tareas.escudo.tipo, acc.nombre
            ))
        } else {
            anyhow::bail!("No se pudo aplicar el escudo en {}", acc.nombre)
        }
    }

    /// RECONSTRUIDO (pass 3, engine-spec §4, mejor estimación): reintento
    /// tras un error. Lo usa `murderbot-web` POST
    /// /api/emergencia/reintentar/:id (main.rs:841,865). Cuerpo mínimo:
    /// reconecta ADB, vuelve a probar la cuenta (captura + OCR) y, si en
    /// pantalla hay un botón de reintento, lo pulsa una vez. No reinicia
    /// BlueStacks ni mata procesos (eso es trabajo del supervisor) y en
    /// Dry Run no pulsa nada. Error "Cuenta no encontrada" -> 404.
    pub async fn retry_after_error(&self, id: &str) -> anyhow::Result<String> {
        let acc = {
            let st = self.state.read().await;
            st.accounts
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Cuenta no encontrada: {id}"))?
        };
        let dry_run = self.state.read().await.config.dry_run;
        let _guard = self.lock_device(id).await;
        let cli = AdbClient::new(&acc.device);
        let _ = cli.connect_device().await;
        match self.probe_account(id).await {
            Ok((_frame, toks)) => {
                if !dry_run {
                    if let Some((x, y)) = crate::supervisor::retry_button(&toks) {
                        let _ = cli.tap(x, y).await;
                        sleep(Duration::from_millis(1500)).await;
                        let _ = self.probe_account(id).await;
                    }
                }
                self.log(&acc.nombre, "✔ Reintento tras error: la cuenta responde")
                    .await;
                Ok(format!("✔ {} responde de nuevo", acc.nombre))
            }
            Err(e) => {
                self.log(&acc.nombre, format!("❌ Reintento fallido: {e}"))
                    .await;
                Err(e)
            }
        }
    }

    /// RECONSTRUIDO (pass 3, engine-spec §5): vuelve a descubrir las
    /// instancias de BlueStacks y añade las nuevas. Lo usa
    /// `murderbot-web` POST /api/detectar (main.rs:880). Devuelve el
    /// número de cuentas NUEVAS añadidas (las ya conocidas solo se
    /// actualizan: nombre, ancho, alto). No elimina cuentas. Es el mismo
    /// bloque de descubrimiento que `BotEngine::new`, reutilizable.
    pub async fn sync_active_instances(&self) -> usize {
        let bs_insts = if std::env::var_os("ARISTA_STORE_ONLY").is_some(){Vec::new()}else{murderbot_adb::discover_bluestacks(None, true)};
        let mut added = 0usize;
        {
            let mut st = self.state.write().await;
            for (idx, inst) in bs_insts.iter().enumerate() {
                if !inst.online
                    && !st.accounts.values().any(|a| a.puerto == inst.adb_port)
                {
                    continue;
                }
                if let Some(existing) =
                    st.accounts.values_mut().find(|a| a.puerto == inst.adb_port)
                {
                    existing.nombre = inst.display_name.clone();
                    existing.width = inst.width;
                    existing.height = inst.height;
                    continue;
                }
                let id = format!("bs_{}", inst.adb_port);
                let mut acc = AccountConfig {
                    id: id.clone(),
                    nombre: inst.display_name.clone(),
                    device: inst.device(),
                    puerto: inst.adb_port,
                    rol: RoleProfile::Farm,
                    evony_pkg: EVONY_PKG_DEFAULT.into(),
                    width: inst.width,
                    height: inst.height,
                    modo: "rally".into(),
                    corriendo: false,
                    tareas: AccountTasks::default(),
                    rally_role: InstanceRole::Joiner,
                    capabilities: InstanceCapabilities::default(),
                    collective_id: None,
                    collective_key: String::new(),
                    server_id: String::new(),
                    seleccion_jefes: Default::default(),
                    seleccion_jefes_unirse: Default::default(),
                    seleccion_jefes_setter: Default::default(),
                    listas_jefes_migradas: true,
                    perfil_actualizado_en: String::new(),
                };
                let lower = inst.display_name.to_lowercase();
                if idx == 0 {
                    acc.apply_role_preset(RoleProfile::Main);
                } else if lower.contains("sanman chefi") {
                    acc.apply_role_preset(RoleProfile::RallySetter);
                } else if lower.contains("sndman tom") {
                    acc.apply_role_preset(RoleProfile::Trainer);
                } else {
                    acc.apply_role_preset(RoleProfile::Farm);
                }
                let puerto = inst.adb_port;
                let width = inst.width;
                let height = inst.height;
                st.accounts.insert(id.clone(), acc);
                st.runtime.entry(id).or_insert_with(|| AccountRuntime {
                    online: murderbot_adb::is_port_open(puerto),
                    estado: "Detenido".into(),
                    screen: "sin_captura".into(),
                    resolution: format!("{width}x{height}"),
                    shield: "—".into(),
                    last_action: "Listo (motor Rust)".into(),
                    updated_at: Local::now().format("%H:%M:%S").to_string(),
                    ..Default::default()
                });
                added += 1;
            }
        }
        if added > 0 {
            self.save_store().await;
        }
        self.log(
            "SISTEMA",
            format!("✔ Detección: {added} instancia(s) nueva(s)"),
        )
        .await;
        added
    }

    /// Capture a live screenshot via native ADB TCP (no subprocess!) + run RapidOCR once.
    pub async fn probe_account(&self, id: &str) -> Result<(RawFrame, Vec<OcrToken>)> {
        let acc = {
            let st = self.state.read().await;
            st.accounts.get(id).cloned().ok_or_else(|| anyhow::anyhow!("account not found"))?
        };
        let cli = AdbClient::new(&acc.device);
        let online = murderbot_adb::is_port_open(acc.puerto);
        if !online {
            let mut st = self.state.write().await;
            if let Some(rt) = st.runtime.get_mut(id) {
                rt.online = false;
                rt.evony_up = false;
                rt.estado = "Sin conexión".into();
                rt.screen = "offline".into();
            }
            anyhow::bail!("instance offline");
        }

        let now = Local::now().timestamp();
        let cached_up = {
            let st = self.state.read().await;
            st.pidof_cache
                .get(id)
                .and_then(|&(ts, up)| if now - ts < 30 { Some(up) } else { None })
        };
        let evony_up = match cached_up {
            Some(up) => up,
            None => {
                let up = cli.pidof(&acc.evony_pkg).await.unwrap_or(false);
                self.state.write().await.pidof_cache.insert(id.to_string(), (now, up));
                up
            }
        };
        let frame = match cli.screencap_raw().await {
            Ok(f) => f,
            Err(e) => {
                self.log(&acc.nombre, format!("❌ Error captura ADB: {}", e)).await;
                let mut st = self.state.write().await;
                if let Some(rt) = st.runtime.get_mut(id) {
                    rt.last_action = format!("Error ADB: {}", e);
                }
                return Err(e);
            }
        };
        let toks = match self.ocr.read_hud(&frame).await {
            Ok(t) => t,
            Err(e) => {
                self.log(&acc.nombre, format!("❌ Error OCR HUD: {}", e)).await;
                Vec::new()
            }
        };
        let jpeg = frame.to_jpeg(55)?;

        let low = i18n::join_tokens(&toks);
        let disconnected = i18n::has_any(&low, "disconnect");
        let screen = if disconnected {
            "disconnect"
        } else if i18n::is_monthly_card(&low) {
            "monthly_card"
        } else if i18n::has_any(&low, "city_buff") || i18n::has_any(&low, "truce_agreement") {
            "city_buff"
        } else if i18n::has_any(&low, "alliance_war") && i18n::has_any(&low, "war_sub") {
            "alliance_war"
        } else if i18n::is_city(&toks) {
            "city"
        } else if i18n::is_worldmap(&toks) {
            "world_map"
        } else if i18n::has_any(&low, "alliance_war") {
            "alliance_menu"
        } else {
            "other"
        };

        let shield = if evony_up && !disconnected {i18n::extract_shield(&toks)} else {None};
        let preview: Vec<String> = toks
            .iter()
            .filter(|t| t.conf >= 0.65)
            .take(5)
            .map(|t| t.text.clone())
            .collect();

        {
            let mut st = self.state.write().await;
            st.shots_jpeg.insert(acc.puerto, jpeg);
            st.raw_frames.insert(acc.puerto, frame.clone());
            if let Some(rt) = st.runtime.get_mut(id) {
                rt.online = true;
                rt.evony_up = evony_up;
                rt.resolution = format!("{}x{}", frame.width, frame.height);
                rt.screen = screen.into();
                if evony_up && !disconnected {if let Some(v)=crate::operations::stamina(&toks,(frame.width,frame.height)){rt.estamina_actual=Some(v);}}
                rt.desconectada = disconnected;
                if let Some(sh) = shield {
                    rt.shield_hours = i18n::parse_shield_hours(&sh);
                    // RECONSTRUIDO: `murderbot-web` (main.rs:425-439,
                    // viewer.rs:36) deriva la cuenta atrás de
                    // `shield_until` (unix, segundos).
                    rt.shield_until =
                        rt.shield_hours.map(|h| now + (h * 3600.0).round() as i64);
                    rt.shield = sh;
                }
                rt.ocr_preview = preview;
                rt.updated_at = Local::now().format("%H:%M:%S").to_string();
                if disconnected {
                    rt.estado = "Desconectada".into();
                } else if acc.corriendo {
                    rt.estado = "Corriendo".into();
                } else {
                    rt.estado = "Detenido".into();
                }
            }
        }
        if acc.corriendo && evony_up && !disconnected {
            if let Some(event)=crate::operations::victory(&toks){self.record_confirmed(id,event).await;}
        }
        Ok((frame, toks))
    }

    pub async fn refresh_all_parallel(&self) {
        let t0 = std::time::Instant::now();
        murderbot_adb::ensure_adb_server();
        let pairs: Vec<(String, String)> = {
            let st = self.state.read().await;
            let mut v: Vec<_> = st.accounts.values().map(|a| (a.id.clone(), a.device.clone(), a.puerto)).collect();
            v.sort_by_key(|x| x.2);
            v.into_iter().map(|(id, dev, _)| (id, dev)).collect()
        };
        // Pre-connect devices cleanly so HD-Adb daemon doesn't drop concurrent handshakes
        for (_, dev) in &pairs {
            let _ = AdbClient::new(dev).connect_device().await;
        }
        let sem = Arc::new(tokio::sync::Semaphore::new(3));
        let mut handles = Vec::new();
        for (id, _) in pairs {
            let eng = self.clone();
            let s = sem.clone();
            handles.push(tokio::spawn(async move {
                let _permit = s.acquire().await;
                let _ = eng.probe_account(&id).await;
            }));
        }
        for h in handles {
            let _ = h.await;
        }
        let ms = t0.elapsed().as_millis();
        self.log("SISTEMA", format!("✔ Escaneo paralelo ADB+OCR (9 instancias) en {} ms", ms)).await;
    }

    /// Ultra-low-latency hot-path capture + cropped OCR (skips pidof & JPEG encode).
    pub async fn fast_ocr(&self, cli: &AdbClient, box_ref: Option<(i32, i32, i32, i32)>) -> Result<(RawFrame, Vec<OcrToken>)> {
        let frame = cli.screencap_raw().await?;
        let wh = (frame.width, frame.height);
        let box_xy = box_ref.map(|b| scale_ui::scale_box(b, wh));
        let toks = match self.ocr.read_raw(&frame, box_xy).await {
            Ok(t) => t,
            Err(e) => {
                self.log("OCR", format!("❌ Error OCR rápido ({}): {}", cli.device, e)).await;
                Vec::new()
            }
        };
        Ok((frame, toks))
    }

    /// Safely dismiss blocking popups (Rally Monthly Card, purchase/deal modals, Exit Game dialog).
    /// Strictly gem-safe: never taps Buy/Confirm/Quit — only Android Back, top-right X, or Cancel.
    pub async fn dismiss_popup(&self, cli: &AdbClient, wh: (u32, u32), toks: &[OcrToken]) -> bool {
        let low = i18n::join_tokens(toks);
        if i18n::has_any(&low, "exit_game") {
            let (cx, cy) = i18n::find_token(toks, "cancel", 0.45, 0, 0, false)
                .unwrap_or_else(|| scale_ui::scale_pt(EXIT_CANCEL_REF, wh));
            human_tap(cli, cx, cy, 550, 850).await;
            return true;
        }
        if !i18n::is_monthly_card(&low) && !i18n::has_any(&low, "sale_popup") {
            return false;
        }

        // 1) Try Android Back first (closes Rally Monthly Card & Store modals cleanly without tapping Buy)
        let _ = cli.back().await;
        sleep(Duration::from_millis(700)).await;

        let Ok((_, t2)) = self.fast_ocr(cli, None).await else { return true };
        let l2 = i18n::join_tokens(&t2);
        if !i18n::is_monthly_card(&l2) && !i18n::has_any(&l2, "sale_popup") {
            return true;
        }

        // 2) Full-screen purchase/card modals that ignore Android Back -> tap top-right close X (never Buy)
        let (x1, y1) = scale_ui::scale_pt(POPUP_TOP_X_REF, wh);
        human_tap(cli, x1, y1, 550, 800).await;

        let Ok((_, t3)) = self.fast_ocr(cli, None).await else { return true };
        let l3 = i18n::join_tokens(&t3);
        if !i18n::is_monthly_card(&l3) && !i18n::has_any(&l3, "sale_popup") {
            return true;
        }

        // 3) Centered modal X + top-left in-game back arrow fallback
        let (mx, my) = scale_ui::scale_pt(MODAL_CLOSE_X_REF, wh);
        human_tap(cli, mx, my, 400, 600).await;
        let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
        human_tap(cli, bx, by, 500, 750).await;
        true
    }

    async fn navigate_to_alliance_war(&self, acc: &AccountConfig, cli: &AdbClient) -> bool {
        for attempt in 0..6 {
            let Ok((frame, toks)) = self.fast_ocr(cli, None).await else { return false };
            let wh = (frame.width, frame.height);
            let low = i18n::join_tokens(&toks);
            if i18n::has_any(&low, "disconnect") {
                return false;
            }
            if i18n::is_monthly_card(&low) || i18n::has_any(&low, "exit_game") || i18n::has_any(&low, "sale_popup") {
                let was_card = i18n::is_monthly_card(&low);
                if self.dismiss_popup(cli, wh, &toks).await {
                    if was_card {
                        self.log(&acc.nombre, "✖ Cerrada pantalla Rally Monthly Card").await;
                    }
                    continue;
                }
            }
            if i18n::has_any(&low, "alliance_war") && i18n::has_any(&low, "war_sub") {
                return true;
            }
            // Already on Alliance menu -> tap Alliance War directly
            if let Some((wx, wy)) = i18n::find_token(&toks, "alliance_war", 0.5, 0, 0, false) {
                human_tap(cli, wx, wy, 750, 1250).await;
                continue;
            }
            if i18n::is_city(&toks) {
                if let Some((ax, ay)) = i18n::find_token(
                    &toks,
                    "alliance",
                    0.5,
                    scale_ui::scale_x(700, wh.0),
                    scale_ui::scale_y(1300, wh.1),
                    false,
                ) {
                    human_tap(cli, ax, ay - scale_ui::scale_y(10, wh.1), 750, 1250).await;
                    continue;
                }
            }
            if i18n::is_worldmap(&toks) {
                let (gx, gy) = scale_ui::scale_pt(CITY_GLOBE_REF, wh);
                human_tap(cli, gx, gy, 900, 1450).await;
                continue;
            }
            if attempt % 2 == 0 {
                let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
                human_tap(cli, bx, by, 600, 1050).await;
            } else {
                // Safe because we already confirmed we are not on bare City
                let _ = cli.back().await;
                sleep(Duration::from_millis(750)).await;
            }
        }
        false
    }

    async fn run_rally_join(&self, acc:&AccountConfig,cli:&AdbClient)->u32 {
        use crate::rally_manual as rm;
        use crate::collectives::check_target_text;
        let rule=&acc.tareas.rally;
        if !acc.capabilities.can_join() || !rule.manual_enabled() || !self.still_live(acc).await {return 0}
        if !self.navigate_to_alliance_war(acc,cli).await{return 0}
        let mut count=0;
        for _ in 0..rule.por_vuelta.saturating_sub(rule.reserva_marchas).min(6){
            let seen=std::time::Instant::now();
            let Ok((frame,tokens))=self.fast_ocr(cli,None).await else{break};
            let wh=(frame.width,frame.height);
            let low=i18n::join_tokens(&tokens);
            if i18n::is_monthly_card(&low)||i18n::has_any(&low,"sale_popup"){break}
            let mut cards=rm::parse_rally_cards(&tokens,wh);
            let mut selected=None;
            {
                let mut st=self.state.write().await;
                st.tracker.observe_cards(&acc.id,&mut cards,Local::now().timestamp());
                let col=acc.collective_id.as_ref().and_then(|id|st.collectives.get(id)).cloned().unwrap_or_default();
                if col.parada_emergencia {break}
                for card in cards {
                    let txt=i18n::normalize(&card.target_text);
                    let world=acc.tareas.operaciones.mundo_unirse && (txt.contains("world boss")||txt.contains("jefe del mundo"));
                    if !card.safe_join(rule,seen.elapsed(),world){continue}
                    if !world && check_target_text(acc,&col,&st.config.catalogo_jefes,BossListKind::Unirse,&txt).is_err(){continue}
                    selected=Some(card);break;
                }
            }
            let Some(card)=selected else {break};
            let Some(key)=card.stable_id() else {break};
            if !self.still_live(acc).await || !card.in_time(seen.elapsed()){break}
            if cli.tap(card.point.0,card.point.1).await.is_err(){break}
            sleep(Duration::from_millis(650)).await;
            if self.prepare_rally(cli,acc,count>0).await.is_none(){break}
            let Ok((last,ts))=self.fast_ocr(cli,None).await else{break};
            let Some((x,y))=rm::checked_t1(&ts,(last.width,last.height)) else{
                self.log(&acc.nombre,"Unión omitida: una sola T1 o botón Marchar sin verificar").await;break
            };
            if !self.still_live(acc).await || !card.in_time(seen.elapsed()){
                self.log(&acc.nombre,format!("No llega a tiempo · {}",card.timing())).await;
                break
            }
            if cli.tap(x,y).await.is_err(){break}
            sleep(Duration::from_millis(950)).await;
            let Ok((after,proof))=self.fast_ocr(cli,None).await else{break};
            if !rm::parse_rally_cards(&proof,(after.width,after.height)).iter()
                .any(|c|c.joined && c.stable_id().as_ref()==Some(&key)){
                self.log(&acc.nombre,"Unión sin confirmar, no se apunta ni se reintenta en esta vuelta").await;
                break
            }
            if self.record_confirmed(&acc.id,format!("join:{}:{}",key,Local::now().timestamp_millis())).await{count+=1;}
        }
        count
    }

    async fn run_boss_hunt(&self,acc:&AccountConfig,cli:&AdbClient)->u32{
        use crate::{operations as op,rally_manual as rm,collectives as co};
        let p=&acc.tareas.operaciones;
        let bh=&acc.tareas.boss_hunt;
        if !p.valid() || !(p.buscar || p.crear || p.especiales.values().any(|f|f.activo)){return 0}
        let Ok((_,mut tokens))=self.fast_ocr(cli,None).await else{return 0};
        let mut text=i18n::join_tokens(&tokens);
        let mut expected=None;
        let mut ticket=None;
        let scouting = if p.buscar && acc.capabilities.can_scout(){
            let st=self.state.read().await;
            co::validate_membership(acc,&st.collectives).ok().and_then(|g|crate::setter_route::scout(&st.accounts,g)).is_some_and(|a|a.id==acc.id)
        }else{false};
        let setter = p.crear && acc.capabilities.can_start_any();
        let destination=if setter && acc.collective_id.is_some(){
            let state=self.state.read().await;
            let Ok(col)=co::validate_membership(acc,&state.collectives) else{return 0};
            crate::setter_route::next(&state.queues,col,acc,&state.config.catalogo_jefes,Local::now().timestamp())
        }else{None};
        if let Some(b)=&destination {
            if op::exact(&tokens,&["rally","iniciar rally","alliance war","guerra de alianza"]).is_none() &&
              i18n::target_coords(&tokens)!=Some((b.x,b.y)) {
                let Some(map)=self.go_to_boss(acc,cli,&tokens,b).await else{
                    self.log(&acc.nombre,format!("Auto Setter · pendiente {} Nv.{} · X {} Y {} · abre el mapa o el cuadro de coordenadas",b.boss_type,b.tier,b.x,b.y)).await;
                    return 0
                };
                tokens=map;text=i18n::join_tokens(&tokens);
            }
        }
        if (scouting || setter) && (i18n::is_worldmap(&tokens)||i18n::parse_map_coords(&tokens).is_some()) &&
            op::exact(&tokens,&["rally","iniciar rally","alliance war","guerra de alianza"]).is_none(){
            if scouting {
                use crate::models::BossListKind::{Autosetter,Unirse};
                let mut st=self.state.write().await;
                if let (Ok(group),Some(zone))=(co::validate_membership(acc,&st.collectives),&bh.zona_busqueda) {
                    let group_id=group.id.clone();
                    let hits=crate::entities::visible(&tokens,&st.config.catalogo_entidades);
                    if !hits.is_empty() {
                        let found:Vec<_>=hits.into_iter().filter(|(kind,x,y)|zone.contains(*x,*y)
                            && [Unirse,Autosetter].into_iter().any(|k|acc.boss_selection_for(k).entidades.get(*kind)==Some(&true)))
                            .map(|(kind,x,y)|(kind.to_owned(),x,y)).collect();
                        for (kind,x,y) in found {
                            st.entities.report(&group_id,&kind,x,y,&acc.nombre,Local::now().timestamp());
                        }
                        if op::exact(&tokens,&["visitar","visit","explore","explorar","recoger","collect"]).is_some(){return 0}
                    }
                }
            }
            // Open a verified monster's detail card, never an arbitrary map coordinate.
            let st=self.state.read().await;
            let col=acc.collective_id.as_ref().and_then(|id|st.collectives.get(id)).cloned().unwrap_or_default();
            let catalog=&st.config.catalogo_jefes;
            let pending = st.queues.list_prioritized(&col);
            let point=tokens.iter().filter(|t|t.conf>=0.88).filter_map(|t|{
                if !crate::entities::visible(std::slice::from_ref(t),&st.config.catalogo_entidades).is_empty(){return None}
                let tier=if scouting && destination.is_none(){crate::setter_route::source_tier(&st,acc,&col,&t.text)?}
                else {co::check_target_text(acc,&col,catalog,BossListKind::Autosetter,&t.text).ok()?};
                let boss=co::resolve_catalog_boss(&t.text,catalog)?.id.clone();
                if destination.as_ref().is_some_and(|b|b.boss_type!=boss || b.tier!=tier){return None}
                let priority=pending.iter().position(|b| b.status==co::BossStatus::Pending && b.tier==tier && b.boss_type==boss);
                if !scouting && priority.is_none(){return None}
                Some((tier,boss,t.x,t.y,priority.unwrap_or(usize::MAX)))
            }).min_by_key(|v|(v.4,std::cmp::Reverse(v.0)));
            drop(st);
            let Some((tier,boss,x,y,_))=point else{return 0};
            expected=Some((boss,tier));
            if !self.still_live(acc).await || cli.tap(x,y).await.is_err(){return 0}
            sleep(Duration::from_millis(780)).await;
            let Ok((_,full))=self.fast_ocr(cli,None).await else{return 0};
            tokens=full;text=i18n::join_tokens(&tokens);
        }
        let special=if text.contains("world boss")||text.contains("jefe del mundo"){Some("mundo")}
            else if text.contains("alliance boss")||text.contains("jefe de la alianza"){Some("alianza")}else{None};
        let Some((x,y))=op::exact(&tokens,&["rally","iniciar rally","alliance war","guerra de alianza"]) else{return 0};
        if ["pvp","jcj","player city","ciudad de jugador"].iter().any(|k|text.contains(k)){return 0}
        let (formation,preset)=if let Some(kind)=special{
            let Some(f)=p.especiales.get(kind).filter(|f|f.activo) else{return 0};
            if !acc.capabilities.can_start_troops(){return 0}
            (Some(f.formation()),f.preset)
        }else{
            let st=self.state.read().await;
            let col=acc.collective_id.as_ref().and_then(|id|st.collectives.get(id)).cloned().unwrap_or_default();
            if col.parada_emergencia{return 0}
            let catalog=&st.config.catalogo_jefes;
            let mut candidates=tokens.iter().filter(|t|t.conf>=0.85).filter_map(|t|{
                if !crate::entities::visible(std::slice::from_ref(t),&st.config.catalogo_entidades).is_empty(){return None}
                let tier=if scouting && destination.is_none(){crate::setter_route::source_tier(&st,acc,&col,&t.text)?}
                else {co::check_target_text(acc,&col,catalog,BossListKind::Autosetter,&t.text).ok()?};
                let entry=co::resolve_catalog_boss(&t.text,catalog)?;
                Some((entry,tier,co::parse_viking_difficulty(&t.text)))
            });
            let Some((entry,tier,diff))=candidates.next() else{return 0};
            let boss=entry.id.clone();
            if candidates.any(|(other,n,_)|other.id!=boss || n!=tier) || expected.is_some_and(|v|v!=(boss.clone(),tier)){return 0}
            drop(st);
            let xy=i18n::target_coords(&tokens);
            if destination.as_ref().is_some_and(|b|b.boss_type!=boss || b.tier!=tier || Some((b.x,b.y))!=xy || b.difficulty.as_deref()!=diff){return 0}
            if scouting || acc.collective_id.as_ref().is_some_and(|s|!s.is_empty()) {
                let Some((cx,cy))=xy else {return 0};
                let mut state=self.state.write().await;
                let Ok(mut group)=co::validate_membership(acc,&state.collectives).cloned() else {return 0};
                let now=Local::now().timestamp();
                state.queues.purge_expired(&group.id,now);
                if scouting && destination.is_none() {
                    let Some(zone)=bh.zona_busqueda.as_ref() else {return 0};
                    if !zone.contains(cx,cy){return 0}
                    // The selected scout origin replaces the legacy hive-only distance filter.
                    group.filtros.hive_x=Some(zone.x);
                    group.filtros.hive_y=Some(zone.y);
                    group.filtros.distancia_max=i32::from(zone.radio_km);
                    let result=state.queues.enqueue_with_difficulty(&group,&acc.server_id,&boss,tier,diff,cx,cy,
                        co::BossSource::VisualScout,&acc.nombre,Some(1800),now);
                    if let Err(reason)=result {
                        drop(state);self.log(&acc.nombre,format!("Buscador · {reason}")).await;return 0
                    }
                }
                let pending=state.queues.list(&group.id).into_iter().find(|b|
                    b.boss_type==boss && b.tier==tier && b.difficulty.as_deref()==diff && (b.x,b.y)==(cx,cy) && b.status==co::BossStatus::Pending && destination.as_ref().is_none_or(|d|d.id==b.id));
                drop(state);
                if let Some(item)=pending {
                    if !setter {
                        self.log(&acc.nombre,format!("Cola {} · {boss} Nv.{tier} X:{cx} Y:{cy}",group.id)).await;
                        return 0
                    }
                    ticket=Some((group.id,item.id));
                }else{return 0}
            } else if let (Some(hx),Some(hy))=(bh.hive_x,bh.hive_y){
                let Some((cx,cy))=xy else{return 0};
                if (f64::from(cx)-f64::from(hx)).hypot(f64::from(cy)-f64::from(hy))>bh.radio_alianza as f64{return 0}
            }
            if !setter || co::check_instance_boss_allowed_for_list(acc,&col,&self.state.read().await.config.catalogo_jefes,BossListKind::Autosetter,&boss,tier,diff).is_err(){return 0}
            if !crate::setter_route::can_afford(acc,&col,&boss,tier,diff){
                self.log(&acc.nombre,format!("Auto Setter · {boss} Nv.{tier} queda disponible, poder insuficiente o sin formación válida")).await;
                return 0
            }
            if p.una_t1{
                if !acc.capabilities.can_start_t1(){return 0}
                (None,bh.preset)
            }else{
                if !acc.capabilities.can_start_troops(){return 0}
                let power = co::estimated_boss_power_with_diff_m(&col, &boss, tier, diff);
                let Some((final_f, slot)) = bh.setter_march(&boss, tier, power, col.margen_seguridad_pct) else {
                    self.log(&acc.nombre, format!("Auto Setter · {boss} Nv.{tier} omitido. Sin formación compatible o suficiente para {power:.2} M")).await;
                    return 0
                };
                self.log(&acc.nombre, format!("Auto Setter · {boss} Nv.{tier} · {power:.2} M · preset {slot} · {} T{} × {}", final_f.tipo, final_f.nivel, final_f.cantidad)).await;
                (Some(final_f),slot)
            }
        };
        if !self.still_live(acc).await || cli.tap(x,y).await.is_err(){return 0}
        sleep(Duration::from_millis(750)).await;
        let Ok((fr,ts))=self.fast_ocr(cli,None).await else{return 0};
        let Some((x,y))=rm::find_rally_duration_option(&ts,(fr.width,fr.height),5) else{return 0};
        if cli.tap(x,y).await.is_err(){return 0}
        sleep(Duration::from_millis(500)).await;
        let Ok((fr,ts))=self.fast_ocr(cli,None).await else{return 0};
        let Ok((x,y))=rm::verify_rally_duration_selected(&fr,&ts,5) else{return 0};
        if !self.still_live(acc).await || cli.tap(x,y).await.is_err(){return 0}
        sleep(Duration::from_millis(750)).await;
        if self.preset_march(cli,preset).await.is_none(){return 0}
        if let Some(ref f)=formation{
            if self.setter_formation(cli,acc,f).await.is_none(){return 0}
        }
        let Ok((fr,ts))=self.fast_ocr(cli,None).await else{return 0};
        let wh=(fr.width,fr.height);
        let hit=match formation {Some(f)=>rm::last_setter(&ts,wh,&f),None=>rm::checked_t1(&ts,wh)};
        if let Some((x,y))=hit{
            if !self.still_live(acc).await {return 0}
            if let Some((cid,id))=&ticket {
                let mut st=self.state.write().await;
                if co::validate_membership(acc,&st.collectives).is_err()
                    || !st.queues.claim_visible(cid,id,&acc.nombre,Local::now().timestamp()){return 0}
            }
            if cli.tap(x,y).await.is_ok(){
                if let Some((cid,id))=&ticket {
                    self.state.write().await.queues.mark_rally_active(cid,id,300,25,Local::now().timestamp());
                }
                self.log(&acc.nombre,"Rally enviado · pendiente del resultado del jefe").await;
                return 1
            }
        }
        0
    }

    async fn special_cycle(&self,a:&AccountConfig,cli:&AdbClient,dry:bool)->bool{
        use crate::operations as op;
        let p=&a.tareas.operaciones;
        let cal=op::current();
        if !p.valid(){return true}
        if !(cal.retirar || p.explorar || p.cultivar){return false}
        let Ok((fr,ts))=self.fast_ocr(cli,None).await else{return cal.retirar};
        let now=Local::now().timestamp();
        if cal.retirar {
            // Evony can present several marches. Recall only clearly labelled
            // gathering rows and never press a paid confirmation.
            if let Some((x,y))=op::recall(&ts,(fr.width,fr.height)).or_else(||op::tray_return(&fr,&ts)){
                if dry {self.log(&a.nombre,"[DRY-RUN] SvS: retiraría la marcha de recolección verificada").await;}
                else if self.still_live(a).await {
                    let Ok((fresh,again))=self.fast_ocr(cli,None).await else{return true};
                    let next=op::recall(&again,(fresh.width,fresh.height)).or_else(||op::tray_return(&fresh,&again));
                    if !next.is_some_and(|(nx,ny)|(ny-y).abs()<=4 && (nx-x).abs()<=4)
                        || !op::current().retirar || !self.still_live(a).await || cli.tap(x,y).await.is_err(){return true}
                    self.log(&a.nombre,"SvS: retirada solicitada, comprobar el retorno").await;
                }
            }else{self.log(&a.nombre,"SvS: revisa las marchas fuera. No se ve una retirada gratuita verificable").await;}
            return true
        }
        if p.explorar {
            if let Some(report)=op::report(&ts){
                self.log(&a.nombre,format!("Informe OCR · {report}")).await;
                return true
            }
            if let Some((x,y))=op::scout(&ts,p){
                if dry {self.log(&a.nombre,"[DRY-RUN] Explorador: destino verificado, sin enviar").await;}
                else if self.still_live(a).await {
                    let Ok((_,again))=self.fast_ocr(cli,None).await else{return true};
                    if op::scout(&again,p)!=Some((x,y)) || !self.still_live(a).await{return true}
                    if !self.record_confirmed(&a.id,format!("scout:{}:{}:{}",p.x,p.y,Local::now().date_naive())).await || !self.still_live(a).await {return true}
                    let _=cli.tap(x,y).await;
                    self.log(&a.nombre,"Exploración solicitada. Sin ataque automático").await;
                }
                return true
            }
        }
        if p.cultivar{
            let spent=self.state.read().await.runtime.get(&a.id).map(|r|r.oro_hoy).unwrap_or_default();
            if let Some((price,(x,y)))=op::gold(&ts,p,spent){
                if dry {self.log(&a.nombre,format!("[DRY-RUN] Cultivo verificado · {price} de oro, sin pulsar")).await;}
                else if self.still_live(a).await {
                    let Ok((_,again))=self.fast_ocr(cli,None).await else{return true};
                    if op::gold(&again,p,spent)!=Some((price,(x,y))) || !self.still_live(a).await {return true}
                    if !self.record_confirmed(&a.id,format!("gold:{price}:{now}")).await || !self.still_live(a).await {return true}
                    let _=cli.tap(x,y).await;
                    self.log(&a.nombre,format!("Cultivo solicitado · {price} de oro reservado")).await;
                }
                return true
            }
        }
        false
    }

    async fn run_one_cycle(&self, id: String) {
        let _guard=self.lock_device(&id).await;
        let (acc, cfg) = {
            let st = self.state.read().await;
            let Some(a) = st.accounts.get(&id).cloned() else { return };
            (a, st.config.clone())
        };
        if !acc.corriendo {
            return;
        }
        let Ok((_, _)) = self.probe_account(&id).await else { return };
        let rt = {
            let st = self.state.read().await;
            st.runtime.get(&id).cloned().unwrap_or_default()
        };
        if !rt.online || !rt.evony_up || rt.desconectada {
            if rt.desconectada {
                self.log(&acc.nombre, "⚠ Desconexión detectada — pausada por seguridad").await;
            }
            return;
        }

        let cli=AdbClient::new(&acc.device);
        if !cfg.dry_run && acc.collective_id.is_some() && (acc.capabilities.can_scout() || acc.capabilities.can_start_any()) {
            if let Ok((_,ts))=self.fast_ocr(&cli,None).await {
                let mut st=self.state.write().await;
                if let Ok(group)=crate::collectives::validate_membership(&acc,&st.collectives) {
                    let cid=group.id.clone();
                    if let Some((boss,tier,xy))=crate::collectives::defeated_target(&ts,&st.config.catalogo_jefes) {
                        if st.queues.finish_at(&cid,&boss,tier,xy) {
                            drop(st);
                            self.log(&acc.nombre,format!("Victoria confirmada · {boss} Nv.{tier} eliminado de la cola")).await;
                        }
                    }
                }
            }
        }
        let handled=self.special_cycle(&acc,&cli,cfg.dry_run).await;
        if handled && !cfg.dry_run && !crate::operations::current().retirar {return;}
        // Shield threshold warning
        if acc.tareas.escudo.activa {
            if let Some(h) = rt.shield_hours {
                if h < acc.tareas.escudo.horas_antes {
                    self.log(&acc.nombre, format!("⚠ Burbuja baja ({}) < {}h", rt.shield, acc.tareas.escudo.horas_antes)).await;
                }
            }
        }

        if cfg.dry_run {
            if acc.tareas.operaciones.explorar {self.log(&acc.nombre,"[DRY-RUN] Explorador: solo lectura del informe, sin enviar ni atacar").await;}
            let msg = format!("[DRY-RUN] modo={} · screen={} · 🛡 {}", acc.modo, rt.screen, rt.shield);
            // Simulate the new "regalos" task without tapping anything.
            // In Dry Run this is logged on EVERY cycle (not once an hour),
            // so the test can actually see it; in Live the 1 h timer in
            // the Live branch below still applies.
            let mut msg = msg;
            if acc.tareas.operaciones.buscar && acc.capabilities.can_scout() {
                if let Some(zone)=&acc.tareas.boss_hunt.zona_busqueda {
                    msg.push_str(&format!(" · Centro ({},{}) · {} km", zone.x,zone.y,zone.radio_km));
                    if let Ok((_,ts))=self.fast_ocr(&cli,None).await {
                        let detail=crate::operations::exact(&ts,&["rally","iniciar rally","alliance war","guerra de alianza"]).is_some();
                        if let Some((x,y))=i18n::target_coords(&ts).filter(|_|detail) {
                            msg.push_str(&format!(" · Ficha ({x},{y}) {}",if zone.contains(x,y) {"dentro del radio"} else {"fuera del radio"}));
                            if zone.contains(x,y) && !crate::collectives::is_player_or_city_card(&ts) {
                                use crate::collectives as co;
                                let mut state=self.state.write().await;
                                if let Ok(mut group)=co::validate_membership(&acc,&state.collectives).cloned(){
                                    let cat=&state.config.catalogo_jefes;
                                    let mut targets=ts.iter().filter(|t|t.conf>=0.85).filter_map(|t|{
                                        let tier=crate::setter_route::source_tier(&state,&acc,&group,&t.text)?;
                                        Some((co::resolve_catalog_boss(&t.text,cat)?.id.clone(),tier,co::parse_viking_difficulty(&t.text)))
                                    });
                                    if let Some((boss,tier,diff))=targets.next().filter(|_|targets.next().is_none()){
                                        group.filtros.hive_x=Some(zone.x);group.filtros.hive_y=Some(zone.y);
                                        group.filtros.distancia_max=i32::from(zone.radio_km);
                                        match state.dry_queues.enqueue_with_difficulty(&group,&acc.server_id,&boss,tier,diff,x,y,co::BossSource::VisualScout,&acc.nombre,Some(1800),Local::now().timestamp()){
                                            Ok(_)=>msg.push_str(&format!(" · En cola de prueba {boss} Nv.{tier}")),
                                            Err(e)=>msg.push_str(&format!(" · {e}"))
                                        }
                                    }else{msg.push_str(" · Ningún Auto Setter eligió ese jefe y nivel, o ficha ambigua")}
                                }else{msg.push_str(" · Colectivo no válido")}
                            }
                        }else{msg.push_str(" · Sin ficha con coordenadas verificadas")}
                    }
                }else{msg.push_str(" · Falta configurar el centro de búsqueda")}
            }
            if acc.tareas.operaciones.crear {
                let st=self.state.read().await;
                if let Ok(group)=crate::collectives::validate_membership(&acc,&st.collectives) {
                    if let Some(b)=crate::setter_route::next(&st.dry_queues,group,&acc,&st.config.catalogo_jefes,Local::now().timestamp()){
                        msg.push_str(&format!(" · Auto Setter iría a {} Nv.{} X {} Y {} sin enviar",b.boss_type,b.tier,b.x,b.y));
                    }else{msg.push_str(" · Auto Setter sin objetivo compatible. Revisa cola, permisos, lista y marchas")}
                }
            }
            if acc.tareas.regalos.activa {
                msg = format!("{} · recogería regalo", msg);
                self.log(&acc.nombre, "[DRY-RUN] recogería regalo: puntos rojos / ciudadanos / Santa Claus (sin pulsar nada)").await;
            }
            {
                let mut st = self.state.write().await;
                if let Some(r) = st.runtime.get_mut(&id) {
                    r.last_action = msg.clone();
                }
            }
            self.log(&acc.nombre, msg).await;
            return;
        }

        let mut joined = 0u32;
        let mut bosses = 0u32;
        let mut gathered = 0u32;
        let mut gifts = 0u32;
        let now = Local::now().timestamp();

        let is_due = |last_map: &HashMap<(String, String), i64>, task: &str, every_secs: i64| -> bool {
            let prev = last_map.get(&(id.clone(), task.to_string())).copied().unwrap_or(0);
            now - prev >= every_secs.max(30)
        };

        // 1) Auto-Shield (respects cada_minutos)
        if acc.tareas.escudo.activa {
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, "escudo", (acc.tareas.escudo.cada_minutos as i64) * 60)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), "escudo".into()), now);
                let _ = crate::tasks::run_shield_renew(self, &acc, &cli).await;
            }
        }

        if handled || crate::operations::current().retirar {return;}
        // 2) Auto-Join Rallies
        if acc.modo == "rally" || acc.tareas.rally.activa {
            joined = self.run_rally_join(&acc, &cli).await;
        }

        // 2b) No-rallies fallback (task 14, "regalos"): only when no rally
        // was joined in this cycle and the gift timer is due, collect red
        // dots / free gifts in the city, then continue with the periodic
        // tasks below. Rally, shield and SvS logic are untouched.
        if joined == 0 && acc.tareas.regalos.activa {
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, "regalos", (acc.tareas.regalos.cada_horas * 3600.0) as i64)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), "regalos".into()), now);
                gifts = crate::tasks::run_collect_gifts(self, &acc, &cli).await;
            }
        }

        // 3) Boss Hunter / Rally Setter near alliance hive
        if acc.tareas.operaciones.buscar || acc.tareas.operaciones.crear || acc.tareas.operaciones.especiales.values().any(|f|f.activo) {
            bosses = self.run_boss_hunt(&acc, &cli).await;
        }

        // 4) Resource Gathering (blocked automatically during SvS)
        if acc.modo == "recolectar" || acc.tareas.recolectar.activa {
            if cfg.svs || crate::operations::current().activo {
                self.log(&acc.nombre, "🛡 Modo SvS activo: recolección bloqueada por seguridad").await;
            } else {
                gathered = crate::tasks::run_gather(self, &acc, &cli).await;
            }
        }

        // 5) Periodic tasks: Stamina, Alliance Help, Dailies, Chests, Gold Levy, Beauty, Wheel, Train T1, Market
        if acc.tareas.estamina.activa {
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, "estamina", (acc.tareas.estamina.cada_minutos as i64) * 60)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), "estamina".into()), now);
                let _ = crate::tasks::run_stamina(self, &acc, &cli).await;
            }
        }
        if acc.tareas.ayuda.activa {
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, "ayuda", (acc.tareas.ayuda.cada_horas * 3600.0) as i64)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), "ayuda".into()), now);
                let _ = crate::tasks::run_alliance_help(self, &acc, &cli).await;
            }
        }
        if acc.tareas.diarias.activa {
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, "diarias", (acc.tareas.diarias.cada_horas * 3600.0) as i64)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), "diarias".into()), now);
                let _ = crate::tasks::run_daily_rewards(self, &acc, &cli).await;
            }
        }
        if acc.tareas.cofres.activa {
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, "cofres", (acc.tareas.cofres.cada_horas * 3600.0) as i64)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), "cofres".into()), now);
                let _ = crate::tasks::run_open_chests(self, &acc, &cli).await;
            }
        }
        for (active, name, hours, tok, label) in [
            (acc.tareas.recaudar.activa, "recaudar", acc.tareas.recaudar.cada_horas, "levy", "Recaudar oro"),
            (acc.tareas.belleza.activa, "belleza", acc.tareas.belleza.cada_horas, "beauty", "Belleza"),
            (acc.tareas.ruleta.activa, "ruleta", acc.tareas.ruleta.cada_horas, "wheel", "Ruleta"),
            (acc.tareas.entrenar.activa, "entrenar", acc.tareas.entrenar.cada_horas, "train", "Entrenar T1"),
            (acc.tareas.mercado.activa, "mercado", acc.tareas.mercado.cada_horas, "black_market", "Mercado negro"),
        ] {
            if !active {
                continue;
            }
            let due = {
                let st = self.state.read().await;
                is_due(&st.last_task_ts, name, (hours * 3600.0) as i64)
            };
            if due {
                self.state.write().await.last_task_ts.insert((id.clone(), name.into()), now);
                let _ = crate::tasks::run_ocr_menu_task(self, &acc, &cli, tok, label).await;
            }
        }

        {
            let mut st = self.state.write().await;
            if let Some(r) = st.runtime.get_mut(&id) {

                r.recolec_hoy += gathered;
                r.regalos_hoy += gifts;
                r.last_action = format!("[LIVE] +{} rallies · +{} salidas a jefes · +{} recolec. · +{} regalos.", joined, bosses, gathered, gifts);
            }
        }
    }

    pub fn spawn_scheduler(self) {
        tokio::spawn(async move {
            let ocr_errs = self.ocr.warmup_all().await;
            if ocr_errs.is_empty() {
                self.log("SISTEMA", "✔ Motor OCR listo (2 workers de bajo consumo)").await;
            } else {
                for err in ocr_errs {
                    self.log("SISTEMA", format!("❌ Error iniciando OCR ({})", err)).await;
                }
            }
            self.refresh_all_parallel().await;
            let mut last_run: HashMap<String, i64> = HashMap::new();
            loop {
                let (interval, active_ids) = {
                    let mut st = self.state.write().await;
                    let state=&mut *st;
                    state.history.rollover(&mut state.runtime,Local::now().date_naive().to_string());
                    let now = Local::now().timestamp();
                    st.queues.sweep(now);
                    st.dry_queues.sweep(now);
                    st.entities.sweep(now);
                    let ids: Vec<String> = st
                        .accounts
                        .values()
                        .filter(|a| a.corriendo)
                        .map(|a| a.id.clone())
                        .collect();
                    for id in &ids {
                        if let Some(rt) = st.runtime.get_mut(id) {
                            if let Some(sa) = rt.started_at {
                                rt.activo_seg = (now - sa).max(0) as u64;
                            }
                        }
                    }
                    (st.config.intervalo_segundos.max(5) as i64, ids)
                };

                let now = Local::now().timestamp();
                let mut due = Vec::new();
                for id in active_ids {
                    let prev = last_run.get(&id).copied().unwrap_or(0);
                    if now - prev >= interval {
                        last_run.insert(id.clone(), now);
                        due.push(id);
                    }
                }
                // Limit simultaneous account work to keep OCR and emulator memory bounded.
                for chunk in due.chunks(2) {
                    let mut futs = Vec::new();
                    for id in chunk {
                        let eng = self.clone();
                        let idc = id.clone();
                        futs.push(tokio::spawn(async move {
                            eng.run_one_cycle(idc).await;
                        }));
                    }
                    for f in futs {
                        let _ = f.await;
                    }
                }
                sleep(Duration::from_secs(1)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arista_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_test_account(
        id: &str,
        nombre: &str,
        puerto: u16,
        col_id: &str,
        srv: &str,
        key: &str,
    ) -> AccountConfig {
        let mut acc = AccountConfig {
            id: id.into(),
            nombre: nombre.into(),
            device: format!("127.0.0.1:{puerto}"),
            puerto,
            collective_id: Some(col_id.into()),
            collective_key: key.into(),
            server_id: srv.into(),
            listas_jefes_migradas: true,
            ..Default::default()
        };
        acc.corriendo = false;
        acc.tareas.mercado.activa = false;
        acc.tareas.mercado.compras_activas = false;
        acc.tareas.mercado.max_gemas_dia = 0;
        acc.tareas.escudo.max_gemas = 2500;
        acc.tareas.rally.max_segundos = ENFORCED_RALLY_MAX_SECONDS;
        acc.tareas.boss_hunt.activa = false;
        acc.tareas.boss_hunt.rally_minutos = ENFORCED_RALLY_MINUTES;
        acc
    }

    #[tokio::test]
    async fn persists_and_reloads_collectives_and_keys_without_loss() {
        let tmp = test_tmp_dir("collectives_persist_test");
        let store = tmp.join("accounts_rust.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));

        let eng = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr.clone(),
            None,
        );
        {
            let mut st = eng.state.write().await;
            st.accounts.clear();
            st.collectives.clear();
            for (cid, nombre, srv, key, fp) in [
                ("srv239", "Colectivo Servidor 239", "239", "LOCAL-KEY-239-TEST", "fp239abc"),
                ("srv397", "Colectivo Servidor 397", "397", "LOCAL-KEY-397-TEST", "fp397def"),
            ] {
                let mut col = CollectiveConfig::default();
                col.id = cid.into();
                col.nombre = nombre.into();
                col.server_id = srv.into();
                col.key = key.into();
                col.key_fingerprint = fp.into();
                col.sanitize();
                st.collectives.insert(col.id.clone(), col);
            }
            let a239 = make_test_account("bs_15555", "CUENTA_239", 15555, "srv239", "239", "LOCAL-KEY-239-TEST");
            let a397 = make_test_account("bs_15575", "CUENTA_397", 15575, "srv397", "397", "LOCAL-KEY-397-TEST");
            st.accounts.insert(a239.id.clone(), a239);
            st.accounts.insert(a397.id.clone(), a397);
        }
        eng.save_store().await;

        assert!(keys_file.is_file(), "collective-keys.json must be created on save");
        let raw_store = std::fs::read_to_string(&store).expect("read accounts_rust.json");
        assert!(
            !raw_store.contains("LOCAL-KEY-239-TEST") && !raw_store.contains("LOCAL-KEY-397-TEST"),
            "accounts_rust.json must not contain collective keys after save"
        );

        // First reload: collectives and keys must load automatically from collective-keys.json.
        let reloaded = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr.clone(),
            None,
        );
        {
            let st = reloaded.state.read().await;
            assert_eq!(st.collectives.len(), 2);
            let c239 = st.collectives.get("srv239").expect("srv239 loaded");
            assert_eq!(c239.server_id, "239");
            assert_eq!(c239.key, "LOCAL-KEY-239-TEST");
            assert_eq!(c239.key_fingerprint, "fp239abc");
            assert_eq!(c239.setter.rally_minutos, ENFORCED_RALLY_MINUTES);
            assert_eq!(c239.high_tier.rally_minutos, ENFORCED_RALLY_MINUTES);

            let c397 = st.collectives.get("srv397").expect("srv397 loaded");
            assert_eq!(c397.server_id, "397");
            assert_eq!(c397.key, "LOCAL-KEY-397-TEST");
            assert_eq!(c397.key_fingerprint, "fp397def");

            assert!(crate::collectives::validate_membership(&st.accounts["bs_15555"], &st.collectives).is_ok());
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15575"], &st.collectives).is_ok());
        }

        // Save again and reload a second time to verify keys and collectives survive round-trips.
        reloaded.save_store().await;
        let reloaded2 = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr,
            None,
        );
        {
            let st = reloaded2.state.read().await;
            assert_eq!(st.collectives.len(), 2);
            assert_eq!(st.collectives["srv239"].key, "LOCAL-KEY-239-TEST");
            assert_eq!(st.collectives["srv397"].key, "LOCAL-KEY-397-TEST");
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15555"], &st.collectives).is_ok());
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15575"], &st.collectives).is_ok());
        }

        // Optional read-only verification against a real store path when ARISTA_VERIFY_STORE is set.
        if let Ok(real_path) = std::env::var("ARISTA_VERIFY_STORE") {
            let text = std::fs::read_to_string(&real_path).expect("read ARISTA_VERIFY_STORE");
            let saved: PersistedStore =
                serde_json::from_str(&text).expect("parse PersistedStore");
            let mut cols = HashMap::new();
            for mut col in saved.colectivos {
                col.sanitize();
                cols.insert(col.id.clone(), col);
            }
            let mut accs = HashMap::new();
            for acc in saved.instancias {
                accs.insert(acc.id.clone(), acc);
            }
            let keys_override = std::env::var("ARISTA_VERIFY_KEYS")
                .ok()
                .map(PathBuf::from)
                .unwrap_or_else(crate::collective_keys::default_collective_keys_path);
            if keys_override.is_file() {
                let ext = crate::collective_keys::load_collective_keys(&keys_override)
                    .expect("load collective-keys.json");
                crate::collective_keys::apply_collective_keys(&ext, &mut cols, &mut accs);
            }
            for (cid, srv) in [("srv239", "239"), ("srv397", "397")] {
                let c = cols.get(cid).expect("expected collective present");
                assert_eq!(c.server_id, srv);
                assert!(!c.key.trim().is_empty());
                assert_eq!(c.setter.rally_minutos, ENFORCED_RALLY_MINUTES);
                assert_eq!(c.high_tier.rally_minutos, ENFORCED_RALLY_MINUTES);
            }
            let mut sorted_accs: Vec<&AccountConfig> = accs.values().collect();
            sorted_accs.sort_by_key(|a| a.puerto);
            let mut srv239_cnt = 0usize;
            let mut srv397_cnt = 0usize;
            for acc in &sorted_accs {
                assert!(!acc.corriendo, "account should be paused");
                assert!(!acc.tareas.mercado.activa, "black market must be disabled");
                assert!(!acc.tareas.mercado.compras_activas, "black market purchases must be disabled");
                assert!(!acc.tareas.mercado.puede_ejecutar_compras(), "black market must not execute");
                assert_eq!(acc.tareas.escudo.max_gemas, 2500, "shield gem cap must be 2500");
                assert_eq!(acc.tareas.rally.effective_max_segundos(), ENFORCED_RALLY_MAX_SECONDS);
                assert_eq!(acc.tareas.boss_hunt.rally_minutos, ENFORCED_RALLY_MINUTES);
                assert!(!acc.tareas.boss_hunt.activa, "boss_hunt must be inactive");
                match acc.collective_id.as_deref() {
                    Some("srv239") => srv239_cnt += 1,
                    Some("srv397") => srv397_cnt += 1,
                    _ => {}
                }
                if acc.collective_id.is_some() {
                    assert!(
                        crate::collectives::validate_membership(acc, &cols).is_ok(),
                        "membership validation failed for {}",
                        acc.nombre
                    );
                }
                let (u_bosses, u_lvls) = crate::collectives::count_boss_selection_stats(
                    &acc.seleccion_jefes_unirse,
                    &saved.config.catalogo_jefes,
                );
                let (m_bosses, m_lvls) = crate::collectives::count_boss_selection_stats(
                    &acc.seleccion_jefes_setter,
                    &saved.config.catalogo_jefes,
                );
                let u_ent = acc.seleccion_jefes_unirse.entidades.values().filter(|&&v| v).count();
                let m_ent = acc.seleccion_jefes_setter.entidades.values().filter(|&&v| v).count();
                eprintln!(
                    "AUDIT_ACC|{}|p={}|col={}|srv={}|unirse={}/{} ({} lvls, ent={})|matar={}/{} ({} lvls, ent={})|mn_act={}|mn_comp={}|esc_max={}|ral_s={}|bh_m={}",
                    acc.nombre,
                    acc.puerto,
                    acc.collective_id.as_deref().unwrap_or(""),
                    acc.server_id,
                    u_bosses,
                    saved.config.catalogo_jefes.len(),
                    u_lvls,
                    u_ent,
                    m_bosses,
                    saved.config.catalogo_jefes.len(),
                    m_lvls,
                    m_ent,
                    acc.tareas.mercado.activa,
                    acc.tareas.mercado.compras_activas,
                    acc.tareas.escudo.max_gemas,
                    acc.tareas.rally.effective_max_segundos(),
                    acc.tareas.boss_hunt.rally_minutos,
                );
            }
            assert_eq!(srv239_cnt, 3, "expected 3 accounts in srv239");
            assert_eq!(srv397_cnt, 6, "expected 6 accounts in srv397");
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn migrates_inline_keys_to_collective_keys_and_strips_accounts_json_without_loss() {
        let tmp = test_tmp_dir("collectives_migrate_test");
        let store = tmp.join("accounts_rust.json");
        let keys_file = tmp.join("nested").join("AristaBot").join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));

        let mut c239 = CollectiveConfig::default();
        c239.id = "srv239".into();
        c239.nombre = "Colectivo 239".into();
        c239.server_id = "239".into();
        c239.key = "FAKE-MIGRATE-KEY-239".into();
        c239.key_fingerprint = "FP239AAA".into();
        c239.sanitize();

        let mut c397 = CollectiveConfig::default();
        c397.id = "srv397".into();
        c397.nombre = "Colectivo 397".into();
        c397.server_id = "397".into();
        c397.key = "FAKE-MIGRATE-KEY-397".into();
        c397.key_fingerprint = "FP397BBB".into();
        c397.sanitize();

        let mut instances = Vec::new();
        for (idx, (id, name, port)) in [
            ("bs_15555", "ACC_239_1", 15555u16),
            ("bs_15585", "ACC_239_2", 15585),
            ("bs_15615", "ACC_239_3", 15615),
        ]
        .into_iter()
        .enumerate()
        {
            let mut acc = make_test_account(id, name, port, "srv239", "239", "FAKE-MIGRATE-KEY-239");
            acc.seleccion_jefes_unirse.personalizada = true;
            acc.seleccion_jefes_unirse.reglas.insert(
                "ymir".into(),
                BossInstanceRule {
                    activo: true,
                    nivel_min: 1,
                    nivel_max: (idx as u8) + 3,
                    niveles_activos: vec![1, 2, 3],
                    dificultades: HashMap::new(),
                },
            );
            acc.seleccion_jefes_setter.personalizada = true;
            acc.seleccion_jefes_setter.reglas.insert(
                "cerberus".into(),
                BossInstanceRule {
                    activo: true,
                    nivel_min: 1,
                    nivel_max: 2,
                    niveles_activos: vec![1, 2],
                    dificultades: HashMap::new(),
                },
            );
            instances.push(acc);
        }
        for (id, name, port) in [
            ("bs_15565", "ACC_397_1", 15565u16),
            ("bs_15575", "ACC_397_2", 15575),
            ("bs_15595", "ACC_397_3", 15595),
            ("bs_15635", "ACC_397_4", 15635),
            ("bs_15645", "ACC_397_5", 15645),
            ("bs_15655", "ACC_397_6", 15655),
        ] {
            let mut acc = make_test_account(id, name, port, "srv397", "397", "FAKE-MIGRATE-KEY-397");
            acc.seleccion_jefes_unirse.personalizada = true;
            acc.seleccion_jefes_unirse.reglas.insert(
                "hydra".into(),
                BossInstanceRule {
                    activo: true,
                    nivel_min: 1,
                    nivel_max: 2,
                    niveles_activos: vec![1, 2],
                    dificultades: HashMap::new(),
                },
            );
            instances.push(acc);
        }

        let legacy = PersistedStore {
            config: GlobalConfig::default(),
            instancias: instances.clone(),
            colectivos: vec![c239, c397],
            seleccion_jefes_preestablecida: None,
        };
        std::fs::write(&store, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();
        assert!(!keys_file.exists());

        // First load migrates inline keys -> nested/AristaBot/collective-keys.json,
        // verifies reading back from the new location, and strips keys from accounts_rust.json.
        let eng = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr.clone(),
            None,
        );
        assert!(keys_file.is_file(), "migration must create nested dir and collective-keys.json");

        let migrated_raw_store = std::fs::read_to_string(&store).unwrap();
        assert!(!migrated_raw_store.contains("FAKE-MIGRATE-KEY-239"));
        assert!(!migrated_raw_store.contains("FAKE-MIGRATE-KEY-397"));

        // Verify accounts_rust.json retained every non-key field intact.
        let parsed_after: PersistedStore = serde_json::from_str(&migrated_raw_store).unwrap();
        assert_eq!(parsed_after.instancias.len(), 9);
        assert_eq!(parsed_after.colectivos.len(), 2);
        for c in &parsed_after.colectivos {
            assert!(c.key.is_empty());
            assert!(!c.key_fingerprint.is_empty());
            assert_eq!(c.setter.rally_minutos, ENFORCED_RALLY_MINUTES);
            assert_eq!(c.high_tier.rally_minutos, ENFORCED_RALLY_MINUTES);
        }
        for a in &parsed_after.instancias {
            assert!(a.collective_key.is_empty());
            assert!(!a.corriendo);
            assert!(!a.tareas.mercado.activa);
            assert!(!a.tareas.mercado.compras_activas);
            assert_eq!(a.tareas.escudo.max_gemas, 2500);
            assert_eq!(a.tareas.rally.max_segundos, ENFORCED_RALLY_MAX_SECONDS);
            assert_eq!(a.tareas.boss_hunt.rally_minutos, ENFORCED_RALLY_MINUTES);
            assert!(a.seleccion_jefes_unirse.personalizada);
        }

        // Verify in-memory state after migration has all 9 valid memberships and no keys leaked in logs.
        {
            let st = eng.state.read().await;
            assert_eq!(st.collectives["srv239"].key, "FAKE-MIGRATE-KEY-239");
            assert_eq!(st.collectives["srv397"].key, "FAKE-MIGRATE-KEY-397");
            for orig in &instances {
                let loaded = &st.accounts[&orig.id];
                assert_eq!(loaded.collective_key, orig.collective_key);
                assert_eq!(loaded.seleccion_jefes_unirse, orig.seleccion_jefes_unirse);
                assert_eq!(loaded.seleccion_jefes_setter, orig.seleccion_jefes_setter);
                assert!(crate::collectives::validate_membership(loaded, &st.collectives).is_ok());
            }
            for log in &st.logs {
                assert!(!log.msg.contains("FAKE-MIGRATE-KEY-239"));
                assert!(!log.msg.contains("FAKE-MIGRATE-KEY-397"));
            }
        }

        // Second reload reads keys solely from collective-keys.json (accounts_rust.json has no keys).
        let reloaded = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr,
            None,
        );
        {
            let st = reloaded.state.read().await;
            assert_eq!(st.collectives["srv239"].key, "FAKE-MIGRATE-KEY-239");
            assert_eq!(st.collectives["srv397"].key, "FAKE-MIGRATE-KEY-397");
            for orig in &instances {
                let loaded = &st.accounts[&orig.id];
                assert!(crate::collectives::validate_membership(loaded, &st.collectives).is_ok());
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn external_collective_keys_file_takes_precedence_over_accounts_json() {
        let tmp = test_tmp_dir("collectives_precedence_test");
        let store = tmp.join("accounts_rust.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));

        let mut col = CollectiveConfig::default();
        col.id = "srv239".into();
        col.server_id = "239".into();
        col.key = "OLD-INLINE-KEY-239".into();
        let acc = make_test_account("bs_15555", "ACC_239", 15555, "srv239", "239", "OLD-INLINE-KEY-239");

        let legacy = PersistedStore {
            config: GlobalConfig::default(),
            instancias: vec![acc],
            colectivos: vec![col],
            seleccion_jefes_preestablecida: None,
        };
        std::fs::write(&store, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();

        let mut ext = crate::collective_keys::CollectiveKeysStore::default();
        ext.colectivos.insert("srv239".into(), "NEW-EXTERNAL-KEY-239".into());
        ext.instancias.insert("bs_15555".into(), "NEW-EXTERNAL-KEY-239".into());
        crate::collective_keys::save_collective_keys_verified(&keys_file, &ext).unwrap();

        let eng = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr,
            None,
        );
        {
            let st = eng.state.read().await;
            assert_eq!(st.collectives["srv239"].key, "NEW-EXTERNAL-KEY-239");
            assert_eq!(st.accounts["bs_15555"].collective_key, "NEW-EXTERNAL-KEY-239");
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15555"], &st.collectives).is_ok());
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn failed_migration_write_leaves_accounts_json_and_keys_intact() {
        let tmp = test_tmp_dir("collectives_fail_migrate_test");
        let store = tmp.join("accounts_rust.json");
        // Point collective_keys_path to an existing directory so writing MUST fail safely.
        let unwritable_keys_path = tmp.join("blocked_as_dir");
        std::fs::create_dir_all(&unwritable_keys_path).unwrap();
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));

        let mut col = CollectiveConfig::default();
        col.id = "srv397".into();
        col.server_id = "397".into();
        col.key = "KEEP-SAFE-KEY-397".into();
        let acc = make_test_account("bs_15565", "ACC_397", 15565, "srv397", "397", "KEEP-SAFE-KEY-397");

        let legacy = PersistedStore {
            config: GlobalConfig::default(),
            instancias: vec![acc],
            colectivos: vec![col],
            seleccion_jefes_preestablecida: None,
        };
        std::fs::write(&store, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();

        let eng = BotEngine::new_with_keys_path(
            store.clone(),
            unwritable_keys_path.clone(),
            tmp.join("tpl"),
            ocr,
            None,
        );

        // Keys MUST remain in accounts_rust.json AND loaded in memory.
        let raw_after = std::fs::read_to_string(&store).unwrap();
        assert!(
            raw_after.contains("KEEP-SAFE-KEY-397"),
            "accounts_rust.json must keep inline keys if migration could not be verified"
        );
        {
            let st = eng.state.read().await;
            assert_eq!(st.collectives["srv397"].key, "KEEP-SAFE-KEY-397");
            assert_eq!(st.accounts["bs_15565"].collective_key, "KEEP-SAFE-KEY-397");
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15565"], &st.collectives).is_ok());
            assert!(st.logs.iter().any(|l| l.msg.contains('⚠')));
            for l in &st.logs {
                assert!(!l.msg.contains("KEEP-SAFE-KEY-397"));
            }
        }
        // Calling persist_store while keys path is unwritable must fail without stripping accounts_rust.json.
        assert!(eng.persist_store().await.is_err());
        let raw_after_persist = std::fs::read_to_string(&store).unwrap();
        assert!(raw_after_persist.contains("KEEP-SAFE-KEY-397"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn minimal_collective_keys_file_hydrates_only_matching_server_members() {
        let tmp = test_tmp_dir("collectives_minimal_keys_test");
        let store = tmp.join("accounts_rust.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));

        let mut col = CollectiveConfig::default();
        col.id = "srv239".into();
        col.server_id = "239".into();
        col.key = String::new();

        let good_acc = make_test_account("bs_15555", "GOOD_239", 15555, "srv239", "239", "");
        let wrong_srv = make_test_account("bs_15565", "WRONG_397", 15565, "srv239", "397", "");

        let persisted = PersistedStore {
            config: GlobalConfig::default(),
            instancias: vec![good_acc, wrong_srv],
            colectivos: vec![col],
            seleccion_jefes_preestablecida: None,
        };
        std::fs::write(&store, serde_json::to_string_pretty(&persisted).unwrap()).unwrap();

        std::fs::write(
            &keys_file,
            r#"{"version":1,"colectivos":{"srv239":"MINIMAL-KEY-239"}}"#,
        )
        .unwrap();

        let eng = BotEngine::new_with_keys_path(
            store.clone(),
            keys_file.clone(),
            tmp.join("tpl"),
            ocr,
            None,
        );
        {
            let st = eng.state.read().await;
            assert_eq!(st.collectives["srv239"].key, "MINIMAL-KEY-239");
            assert_eq!(st.accounts["bs_15555"].collective_key, "MINIMAL-KEY-239");
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15555"], &st.collectives).is_ok());
            assert!(st.accounts["bs_15565"].collective_key.is_empty());
            assert!(crate::collectives::validate_membership(&st.accounts["bs_15565"], &st.collectives).is_err());
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
