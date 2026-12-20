//! Async multi-account Tokio engine with native ADB TCP capture, Pandora Games task parity,
//! Role Profiles, SvS guard, and Boss Hunter / Rally Setter near the alliance hive.

use crate::i18n::{self, OcrToken};
use crate::models::*;
use crate::ocr_worker::OcrWorker;
use crate::scale_ui;
use anyhow::Result;
use chrono::Local;
use murderbot_adb::{AdbClient, RawFrame};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::RwLock;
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
const BACK_ARROW_REF: (i32, i32) = (80, 72);
const EXIT_CANCEL_REF: (i32, i32) = (360, 1134);
const POPUP_TOP_X_REF: (i32, i32) = (1016, 48);
const MODAL_CLOSE_X_REF: (i32, i32) = (955, 405);
const CITY_GLOBE_REF: (i32, i32) = (994, 1790);
const MARCH_BTN_REF: (i32, i32) = (810, 1830);
// Strictly above the bottom Auto-Join bar (y ~ 1750..1880) so Auto-Join is never scanned as Join
const RALLY_STRIP_REF: (i32, i32, i32, i32) = (740, 200, 1080, 1650);
const MARCH_SETUP_BOX_REF: (i32, i32, i32, i32) = (0, 1320, 1080, 1920);

const PRESET_SLOTS_REF: &[(i32, i32)] = &[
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
    pub config: GlobalConfig,
    pub accounts: HashMap<String, AccountConfig>,
    pub runtime: HashMap<String, AccountRuntime>,
    pub shots_jpeg: HashMap<u16, Vec<u8>>,
    pub raw_frames: HashMap<u16, RawFrame>,
    pub logs: VecDeque<LogEntry>,
    pub started_at: i64,
    pub last_task_ts: HashMap<(String, String), i64>,
    pub pidof_cache: HashMap<String, (i64, bool)>,
}

#[derive(Clone)]
pub struct BotEngine {
    pub state: Arc<RwLock<EngineState>>,
    pub ocr: OcrWorker,
    pub store_path: PathBuf,
    pub templates_dir: PathBuf,
}

impl BotEngine {
    pub fn new(
        store_path: PathBuf,
        templates_dir: PathBuf,
        ocr: OcrWorker,
        pandora_import_path: Option<&Path>,
    ) -> Self {
        let _ = std::fs::create_dir_all(&templates_dir);
        let mut state = EngineState {
            config: GlobalConfig::default(),
            accounts: HashMap::new(),
            runtime: HashMap::new(),
            shots_jpeg: HashMap::new(),
            raw_frames: HashMap::new(),
            logs: VecDeque::with_capacity(400),
            started_at: Local::now().timestamp(),
            last_task_ts: HashMap::new(),
            pidof_cache: HashMap::new(),
        };

        // 1) Load persisted Rust store if present
        if let Ok(text) = std::fs::read_to_string(&store_path) {
            if let Ok(saved) = serde_json::from_str::<PersistedStore>(&text) {
                state.config = saved.config;
                for mut acc in saved.instancias {
                    acc.corriendo = false;
                    state.accounts.insert(acc.id.clone(), acc);
                }
            }
        }

        // 2) Auto-discover BlueStacks instances
        let bs_insts = murderbot_adb::discover_bluestacks(None, true);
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

        let eng = Self {
            state: Arc::new(RwLock::new(state)),
            ocr,
            store_path,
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

    fn is_error_or_warn(msg: &str) -> bool {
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
        let payload = {
            let st = self.state.read().await;
            let mut list: Vec<AccountConfig> = st.accounts.values().cloned().collect();
            list.sort_by_key(|a| a.puerto);
            PersistedStore {
                config: st.config.clone(),
                instancias: list,
            }
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload) {
            let _ = tokio::fs::write(&self.store_path, json).await;
        }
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
        let jpeg = frame.to_jpeg(72)?;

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

        let shield = i18n::extract_shield(&toks);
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
                rt.desconectada = disconnected;
                if let Some(sh) = shield {
                    rt.shield_hours = i18n::parse_shield_hours(&sh);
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

    async fn run_rally_join(&self, acc: &AccountConfig, cli: &AdbClient) -> u32 {
        if !self.navigate_to_alliance_war(acc, cli).await {
            self.log(&acc.nombre, "⚠ No se pudo abrir Alliance War en esta vuelta").await;
            return 0;
        }
        let mut joined = 0u32;
        let mut consecutive_misses = 0u8;
        let max_m = acc.tareas.rally.por_vuelta.saturating_sub(acc.tareas.rally.reserva_marchas).max(1);
        for _ in 0..max_m.min(6) {
            // Cropped OCR ONLY on the right-side Join strip ABOVE the bottom Auto-Join bar
            let Ok((frame, toks)) = self.fast_ocr(cli, Some(RALLY_STRIP_REF)).await else { break };
            let wh = (frame.width, frame.height);
            let strip_low = i18n::join_tokens(&toks);
            if i18n::is_monthly_card(&strip_low) {
                self.dismiss_popup(cli, wh, &toks).await;
                self.log(&acc.nombre, "✖ Cerrada pantalla Rally Monthly Card").await;
                continue;
            }
            let join_pts = i18n::parse_join_buttons(&toks, wh);
            let Some((jx, jy)) = join_pts.first().copied() else {
                // Verify we aren't blocked by a Rally Monthly Card / popup before stopping
                if let Ok((_, full_toks)) = self.fast_ocr(cli, None).await {
                    let full_low = i18n::join_tokens(&full_toks);
                    if i18n::is_monthly_card(&full_low) || i18n::has_any(&full_low, "sale_popup") {
                        self.dismiss_popup(cli, wh, &full_toks).await;
                        self.log(&acc.nombre, "✖ Cerrado popup que bloqueaba Alliance War").await;
                        continue;
                    }
                }
                break;
            };

            human_tap(cli, jx, jy, 500, 820).await;

            // CRITICAL: Verify March Setup screen actually opened before tapping Preset / March!
            // Blindly tapping MARCH_BTN_REF (810, 1830) while still on Alliance War hits the
            // "Auto-Join" button (780, 1825), which triggers the Rally Monthly Card popup!
            let is_march_setup = |mtoks: &[OcrToken]| -> bool {
                let mlow = i18n::join_tokens(mtoks);
                (i18n::has_any(&mlow, "march") || i18n::has_any(&mlow, "preset"))
                    && !i18n::is_monthly_card(&mlow)
                    && !i18n::has_any(&mlow, "auto_join")
            };

            let mut mtoks = match self.fast_ocr(cli, Some(MARCH_SETUP_BOX_REF)).await {
                Ok((_, t)) => t,
                Err(_) => break,
            };
            if !is_march_setup(&mtoks) {
                let mlow = i18n::join_tokens(&mtoks);
                if !i18n::is_monthly_card(&mlow) {
                    sleep(Duration::from_millis(450)).await;
                    if let Ok((_, t_retry)) = self.fast_ocr(cli, Some(MARCH_SETUP_BOX_REF)).await {
                        mtoks = t_retry;
                    }
                }
            }
            if !is_march_setup(&mtoks) {
                // March Setup did NOT open (rally expired, marches full, low stamina, or popup).
                // Never tap Preset/March blindly — dismiss any popup and skip safely.
                if let Ok((_, full_toks)) = self.fast_ocr(cli, None).await {
                    if self.dismiss_popup(cli, wh, &full_toks).await {
                        self.log(&acc.nombre, "✖ Cerrada pantalla Rally Monthly Card / popup").await;
                    }
                }
                consecutive_misses += 1;
                if consecutive_misses >= 2 {
                    break;
                }
                continue;
            }
            consecutive_misses = 0;

            // Select preset slot (1..8) -> March (using OCR-located March button when available)
            let slot = (acc.tareas.rally.preset as usize).saturating_sub(1);
            if let Some(&pref) = PRESET_SLOTS_REF.get(slot) {
                let (px, py) = scale_ui::scale_pt(pref, wh);
                human_tap(cli, px, py, 320, 620).await;
            }
            let (mx, my) = i18n::find_token(
                &mtoks,
                "march",
                0.5,
                scale_ui::scale_x(550, wh.0),
                scale_ui::scale_y(1650, wh.1),
                true,
            )
            .unwrap_or_else(|| scale_ui::scale_pt(MARCH_BTN_REF, wh));
            human_tap(cli, mx, my, 450, 800).await;
            joined += 1;
        }
        if joined > 0 {
            self.log(&acc.nombre, format!("✔ Unido a {} rally(s) (Preset {})", joined, acc.tareas.rally.preset)).await;
        }
        joined
    }

    async fn run_boss_hunt(&self, acc: &AccountConfig, cli: &AdbClient) -> u32 {
        // Ensure world map
        let Ok((frame, toks)) = self.probe_account(&acc.id).await else { return 0 };
        let wh = (frame.width, frame.height);
        if !i18n::is_worldmap(&toks) {
            if i18n::is_city(&toks) {
                let (gx, gy) = scale_ui::scale_pt(CITY_GLOBE_REF, wh);
                let _ = cli.tap(gx, gy).await;
                sleep(Duration::from_millis(1400)).await;
            } else {
                return 0;
            }
        }
        let Ok((frame2, toks2)) = self.probe_account(&acc.id).await else { return 0 };
        let wh2 = (frame2.width, frame2.height);
        // Check alliance hive proximity
        if let (Some(cur), Some(hx), Some(hy)) = (
            i18n::parse_map_coords(&toks2),
            acc.tareas.boss_hunt.hive_x,
            acc.tareas.boss_hunt.hive_y,
        ) {
            let dist = (((cur.0 - hx).pow(2) + (cur.1 - hy).pow(2)) as f64).sqrt();
            if dist > acc.tareas.boss_hunt.radio_alianza as f64 {
                self.log(&acc.nombre, format!("⚠ Fuera del radio de alianza ({:.0} > {})", dist, acc.tareas.boss_hunt.radio_alianza)).await;
                return 0;
            }
        }
        for t in &toks2 {
            if let Some(canon) = i18n::canonical_boss(&t.text) {
                if acc.tareas.boss_hunt.jefes.iter().any(|j| j.eq_ignore_ascii_case(canon)) {
                    let _ = cli.tap(t.x, t.y).await;
                    sleep(Duration::from_millis(900)).await;
                    let Ok((_, rtoks)) = self.probe_account(&acc.id).await else { return 0 };
                    let key = if acc.tareas.boss_hunt.modo == "rally" { "rally" } else { "attack" };
                    if let Some((bx, by)) = i18n::find_token(&rtoks, key, 0.5, 0, 0, false) {
                        let _ = cli.tap(bx, by).await;
                        sleep(Duration::from_millis(800)).await;
                        if acc.tareas.boss_hunt.modo == "rally" {
                            // Confirm 5m rally default
                            let (cx, cy) = scale_ui::scale_pt((540, 1210), wh2);
                            let _ = cli.tap(cx, cy).await;
                            sleep(Duration::from_millis(700)).await;
                        }
                        let slot = (acc.tareas.boss_hunt.preset as usize).saturating_sub(1);
                        if let Some(&pref) = PRESET_SLOTS_REF.get(slot) {
                            let (px, py) = scale_ui::scale_pt(pref, wh2);
                            let _ = cli.tap(px, py).await;
                            sleep(Duration::from_millis(300)).await;
                        }
                        let (mx, my) = scale_ui::scale_pt(MARCH_BTN_REF, wh2);
                        let _ = cli.tap(mx, my).await;
                        self.log(&acc.nombre, format!("✔ Jefe {} despachado ({})", canon, acc.tareas.boss_hunt.modo)).await;
                        return 1;
                    }
                }
            }
        }
        0
    }

    async fn run_one_cycle(&self, id: String) {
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

        // Shield threshold warning
        if acc.tareas.escudo.activa {
            if let Some(h) = rt.shield_hours {
                if h < acc.tareas.escudo.horas_antes {
                    self.log(&acc.nombre, format!("⚠ Burbuja baja ({}) < {}h", rt.shield, acc.tareas.escudo.horas_antes)).await;
                }
            }
        }

        if cfg.dry_run {
            let msg = format!("[DRY-RUN] modo={} · screen={} · 🛡 {}", acc.modo, rt.screen, rt.shield);
            {
                let mut st = self.state.write().await;
                if let Some(r) = st.runtime.get_mut(&id) {
                    r.last_action = msg.clone();
                }
            }
            self.log(&acc.nombre, msg).await;
            return;
        }

        let cli = AdbClient::new(&acc.device);
        let mut joined = 0u32;
        let mut bosses = 0u32;
        let mut gathered = 0u32;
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

        // 2) Auto-Join Rallies
        if acc.modo == "rally" || acc.tareas.rally.activa {
            joined = self.run_rally_join(&acc, &cli).await;
        }

        // 3) Boss Hunter / Rally Setter near alliance hive
        if acc.modo == "jefes" || acc.tareas.boss_hunt.activa {
            bosses = self.run_boss_hunt(&acc, &cli).await;
        }

        // 4) Resource Gathering (blocked automatically during SvS)
        if acc.modo == "recolectar" || acc.tareas.recolectar.activa {
            if cfg.svs {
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
                r.rallies_hoy += joined;
                r.rallies_total += joined;
                r.jefes_hoy += bosses;
                r.recolec_hoy += gathered;
                r.last_action = format!("[LIVE] +{} rallies · +{} jefes · +{} recolec.", joined, bosses, gathered);
            }
        }
    }

    pub fn spawn_scheduler(self) {
        tokio::spawn(async move {
            let ocr_errs = self.ocr.warmup_all().await;
            if ocr_errs.is_empty() {
                self.log("SISTEMA", "✔ Motor OCR listo (3 workers en paralelo)").await;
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
                    let now = Local::now().timestamp();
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
                // Run up to 3 accounts concurrently via Tokio
                for chunk in due.chunks(3) {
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
