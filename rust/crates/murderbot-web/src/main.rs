//! Arista Bot Control Center — Native Axum HTTP server (`http://127.0.0.1:8800`)
//! featuring Ant Design 5 dark theme, Role Profiles, Boss Hunter / Rally Setter,
//! SvS Mode, T1 Horse Calculator, Visual Template Cropper, and Live Native ADB TCP Screenshots.

use axum::{
    extract::{Path as AxPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    middleware,
    response::{Html, IntoResponse, Json},
    routing::{get, post},
    Router,
};
use chrono::{Local, TimeZone};
use murderbot_core::{
    collectives::{
        self, BossSelectionConfig, BossSource, CollectiveConfig, ExternalBossInput,
        ExternalBossProvider, LocalIScoutApiProvider, PowerVerdict,
    },
    engine::BotEngine,
    i18n,
    models::{
        AccountConfig, AccountTasks, BossCatalogEntry, BossListKind, BossSelectionPreset,
        GatherTask, GlobalConfig, InstanceBossSelection, InstanceCapabilities, InstanceRole,
        KillRallyTroopRule, MapEntityCatalogEntry, MarketTask, PresetApplyScope, RallyTask,
        RoleProfile, BLACK_MARKET_CATALOG,
    },
    ocr_worker::OcrWorker,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;

mod auth;
mod viewer;
use auth::PanelAuth;

const INDEX_HTML: &str = include_str!("ui.html");
const MOBILE_HTML: &str = include_str!("mobile.html");

fn resolve_repo_root() -> PathBuf {
    for var in ["ARISTA_ROOT", "MURDERBOT_ROOT"] {
        if let Ok(v) = std::env::var(var) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(PathBuf::from);
        for _ in 0..4 {
            if let Some(d) = dir {
                if d.join("ocr_daemon.py").is_file() {
                    return d;
                }
                dir = d.parent().map(PathBuf::from);
            } else {
                break;
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("ocr_daemon.py").is_file() {
            return cwd;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn resolve_python_bin(repo_root: &std::path::Path) -> PathBuf {
    for var in ["ARISTA_PYTHON", "MURDERBOT_PYTHON"] {
        if let Ok(v) = std::env::var(var) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    let candidates = [
        Some(repo_root.join(".venv-win").join("Scripts").join("python.exe")),
        repo_root
            .parent()
            .map(|p| p.join(".venv-win").join("Scripts").join("python.exe")),
        Some(repo_root.join(".venv").join("Scripts").join("python.exe")),
    ];
    for cand in candidates.into_iter().flatten() {
        if cand.is_file() {
            return cand;
        }
    }
    PathBuf::from("python")
}

fn open_browser_silent(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

#[cfg(windows)]
fn watch_console() {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleTitleW(title: *const u16) -> i32;
        fn GetConsoleWindow() -> *mut c_void;
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn IsWindow(hwnd: *mut c_void) -> i32;
    }
    let title: Vec<u16> = "Arista Bot - Cierra esta ventana para apagar el bot\0"
        .encode_utf16().collect();
    // SAFETY: the UTF-16 title lives through the call. A null handler with
    // FALSE restores Ctrl+C processing even when the launcher ignored it.
    let hwnd = unsafe {
        SetConsoleTitleW(title.as_ptr());
        SetConsoleCtrlHandler(None, 0);
        GetConsoleWindow() as usize
    };
    // Some hosts destroy the window without delivering CTRL_CLOSE_EVENT.
    // IsWindow checks existence, so minimizing the console is safe.
    if hwnd != 0 {
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(400));
            // SAFETY: IsWindow accepts stale handles and never dereferences them here.
            if unsafe { IsWindow(hwnd as *mut c_void) } == 0 {
                std::process::exit(0);
            }
        });
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .init();

    let repo_root = resolve_repo_root();
    let python_bin = resolve_python_bin(&repo_root);
    let log_file = repo_root.join("arista-errors.log");

    // Keep diagnostics available after the console closes.
    {
        let lf = log_file.clone();
        std::panic::set_hook(Box::new(move |info| {
            let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
            let line = format!("[{}] PANIC: {}\n", ts, info);
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&lf)
                .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        }));
    }

    let args: Vec<String> = std::env::args().collect();
    let port: u16 = std::env::var("ARISTA_PORT")
        .or_else(|_| std::env::var("MURDERBOT_PORT"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8800);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let url = format!("http://{}", addr);

    // A second launch opens the existing dashboard without starting another bot.
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(_) => {
            println!("[INFO] [SISTEMA] Ya hay una instancia de Arista Bot escuchando en {url}.");
            println!("[INFO] [SISTEMA] Si quieres ver los registros en directo de la instancia activa, abre Arista-Logs.cmd.");
            if !args.iter().any(|a| a == "--no-browser") {
                open_browser_silent(&url);
            }
            return Ok(());
        }
    };

    let auth = PanelAuth::load_or_create()?;

    #[cfg(windows)]
    watch_console();
    println!("Arista Bot  |  {url}");
    println!("Autenticación activa  |  Credencial local: {}", auth.token_path().display());
    println!("Cierra esta ventana o pulsa Ctrl+C para apagar el bot.");
    println!("Cerrar el navegador deja el bot en marcha.\n");

    let ocr_script = repo_root.join("ocr_daemon.py");
    let temp_dir = repo_root.join(".rust_tmp");
    let store_path = repo_root.join("accounts_rust.json");
    let templates_dir = repo_root.join("templates_custom");
    let pandora_import = std::env::var("PANDORA_IMPORT_JSON")
        .ok()
        .map(PathBuf::from);

    let ocr = OcrWorker::new(python_bin.clone(), ocr_script.clone(), temp_dir);
    let engine = BotEngine::new(
        store_path,
        templates_dir,
        ocr,
        pandora_import.as_deref(),
    );
    println!("Claves de colectivo  |  Almacén local: {}", engine.collective_keys_path.display());

    if args.iter().any(|a| a == "--dry-run") {
        engine.state.write().await.config.dry_run = true;
    } else if args.iter().any(|a| a == "--live") {
        let mut st = engine.state.write().await;
        st.config.dry_run = false;
    }
    if args.iter().any(|a| a == "--start-all") {
        let now = Local::now().timestamp();
        let mut st = engine.state.write().await;
        let ids: Vec<String> = st.accounts.keys().cloned().collect();
        for id in ids {
            if let Some(a) = st.accounts.get_mut(&id) {
                a.corriendo = true;
            }
            if let Some(r) = st.runtime.get_mut(&id) {
                r.estado = "Corriendo".into();
                r.started_at = Some(now);
            }
        }
    }

    let mode_lbl = if engine.state.read().await.config.dry_run { "DRY-RUN" } else { "LIVE" };
    engine.log("SISTEMA", format!("✔ Arista Bot iniciado en {} (modo {})", url, mode_lbl)).await;
    if !ocr_script.is_file() {
        engine.log("SISTEMA", format!("❌ No se encuentra ocr_daemon.py en {:?}", ocr_script)).await;
    }
    if !python_bin.is_file() {
        engine.log("SISTEMA", format!("⚠ Python OCR no encontrado en {:?} (usando PATH)", python_bin)).await;
    }

    engine.clone().spawn_scheduler();

    if port == 8800 || std::env::var_os("ARISTA_VIEWER_TEST").is_some() {
        if let Err(e) = viewer::start(engine.clone()).await {
            engine.log("SISTEMA", format!("Visor móvil no disponible: {e}")).await;
        }
    }
    let app = build_router(engine, auth);

    if !args.iter().any(|a| a == "--no-browser") {
        open_browser_silent(&url);
    }
    if let Err(e) = axum::serve(listener, app).await {
        let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!("[{}] [SISTEMA] ❌ Error servidor HTTP: {}\n", ts, e);
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_file)
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        return Err(e.into());
    }
    Ok(())
}

fn build_router(engine: BotEngine, auth: PanelAuth) -> Router {
    let auth_routes = Router::new()
        .route("/login", get(auth::login_page_handler))
        .route("/auth/login", post(auth::login_submit_handler))
        .route("/auth/logout", post(auth::logout_handler))
        .with_state(auth.clone());

    let bot_routes = Router::new()
        .route("/", get(index_handler))
        .route("/m", get(mobile_handler))
        .route("/api/estado", get(api_estado))
        .route("/api/config", post(api_config))
        .route("/api/todas/:accion", post(api_todas))
        .route("/api/accion/:accion/:id", post(api_accion))
        .route("/api/modo/:id/:modo", post(api_modo))
        .route("/api/rol/:id/:rol", post(api_rol))
        .route("/api/autojoin/:id", post(api_autojoin))
        .route("/api/tareas/:id", post(api_tareas))
        .route("/api/instancia/:id/operaciones", post(api_ops))
        .route("/api/aplicar_granjas", post(api_aplicar_granjas))
        .route("/api/probar/:id", post(api_probar))
        .route("/api/shields/:id", post(api_shields))
        .route("/api/emergencia/burbuja/:id", post(api_emergencia_burbuja))
        .route("/api/emergencia/reintentar/:id", post(api_emergencia_reintentar))
        .route("/api/detectar", post(api_detectar))
        .route("/api/agregar", post(api_agregar))
        .route("/api/borrar/:id", post(api_borrar))
        .route("/api/colectivos", get(api_colectivos_list).post(api_colectivos_upsert))
        .route("/api/colectivos/:id/borrar", post(api_colectivos_delete))
        .route("/api/colectivos/:id/generar-clave", post(api_colectivos_generar_clave))
        .route("/api/colectivos/:id/seleccion", post(api_colectivos_seleccion))
        .route("/api/colectivos/:from/copiar-seleccion/:to", post(api_colectivos_copiar_seleccion))
        .route("/api/colectivos/:id/emergencia", post(api_colectivos_emergencia))
        .route("/api/colectivos/:id/cola/agregar", post(api_colectivos_enqueue))
        .route("/api/colectivos/:id/iscout/import", post(api_colectivos_iscout_import))
        .route("/api/colectivos/:id/cola/limpiar", post(api_colectivos_clear_queue))
        .route("/api/colectivos/:id/simular", post(api_colectivos_simular))
        .route("/api/instancia/rol/:id", post(api_instancia_rol))
        .route("/api/instancia/:id/entidad", post(api_entidad))
        .route("/api/instancia/:id/ajustes-setter", post(setter_options))
        .route("/api/instancia/:id/jefes", post(api_instancia_jefes))
        .route("/api/instancia/:id/jefes/copiar-lista", post(api_instancia_copiar_entre_listas))
        .route("/api/instancia/:from/copiar-jefes/:to", post(api_instancia_copiar_jefes))
        .route(
            "/api/instancia/:from/copiar-jefes-colectivo/:col_id",
            post(api_instancia_copiar_jefes_colectivo),
        )
        .route("/api/jefes-preestablecida", get(api_jefes_preestablecida_get))
        .route(
            "/api/jefes-preestablecida/guardar/:id",
            post(api_jefes_preestablecida_guardar),
        )
        .route(
            "/api/jefes-preestablecida/aplicar",
            post(api_jefes_preestablecida_aplicar),
        )
        .route(
            "/api/perfil-preestablecido/guardar/:id",
            post(api_jefes_preestablecida_guardar),
        )
        .route(
            "/api/perfil-preestablecido/aplicar",
            post(api_perfil_preestablecido_aplicar),
        )
        .route("/api/instancia/:id/perfil", post(api_instancia_perfil_guardar))
        .route(
            "/api/instancia/:id/mercado-negro",
            post(api_instancia_mercado_negro),
        )
        .route(
            "/api/instancia/:id/tropas-matar",
            post(api_instancia_tropas_matar),
        )
        .route("/api/catalogo-jefes", get(api_catalogo_jefes_get).post(api_catalogo_jefes_save))
        .route("/api/recoleccion/simular", post(api_recoleccion_simular))
        .route("/api/recoleccion/:id", post(api_recoleccion_save))
        .route("/api/recoleccion/:from/copiar/:to", post(api_recoleccion_copiar))
        .route(
            "/api/recoleccion/:from/copiar-colectivo/:col_id",
            post(api_recoleccion_copiar_colectivo),
        )
        .route("/api/shot/:port", get(api_shot))
        .route("/api/recortar", post(api_recortar))
        .with_state(engine);

    bot_routes
        .merge(auth_routes)
        .layer(middleware::from_fn_with_state(auth, auth::require_auth))
}

#[derive(Deserialize, Default)]
struct ViewQuery {
    view: Option<String>,
}

async fn index_handler(headers: HeaderMap, Query(q): Query<ViewQuery>) -> Html<&'static str> {
    let force_desktop = q.view.as_deref() == Some("desktop");
    let force_mobile = q.view.as_deref() == Some("mobile");
    if force_mobile || (!force_desktop && auth::is_mobile_ua(&headers)) {
        Html(MOBILE_HTML)
    } else {
        Html(INDEX_HTML)
    }
}

async fn mobile_handler() -> Html<&'static str> {
    Html(MOBILE_HTML)
}

fn read_last_file_error(path: &std::path::Path) -> Option<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(4096);
    if start > 0 {
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut buf = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?.trim();
    if let Some(rest) = line.strip_prefix('[') {
        if let Some((ts, after_ts)) = rest.split_once(']') {
            let after_ts = after_ts.trim_start();
            if let Some(rest2) = after_ts.strip_prefix('[') {
                if let Some((tag2, after2)) = rest2.split_once(']') {
                    let tag2 = tag2.trim();
                    let after2 = after2.trim_start();
                    if matches!(tag2, "INFO" | "WARN" | "ERROR") {
                        if let Some(rest3) = after2.strip_prefix('[') {
                            if let Some((acc, msg)) = rest3.split_once(']') {
                                return Some(json!({
                                    "hora": ts.trim(),
                                    "nivel": tag2,
                                    "cuenta": acc.trim(),
                                    "msg": msg.trim(),
                                }));
                            }
                        }
                    }
                    return Some(json!({
                        "hora": ts.trim(),
                        "cuenta": tag2,
                        "msg": after2,
                    }));
                }
            }
            return Some(json!({
                "hora": ts.trim(),
                "cuenta": "SISTEMA",
                "msg": after_ts,
            }));
        }
    }
    Some(json!({ "hora": "", "cuenta": "SISTEMA", "msg": line }))
}

#[derive(Deserialize, Default)]
struct EstadoQuery {
    #[serde(default)]
    rapido: Option<String>,
}

async fn api_estado(State(eng): State<BotEngine>, Query(q): Query<EstadoQuery>) -> Json<Value> {
    let fast = matches!(
        q.rapido.as_deref().map(str::trim),
        Some("1" | "true" | "si" | "yes")
    );
    let st = eng.state.read().await;
    let now = Local::now().timestamp();
    let last_error = st
        .logs
        .iter()
        .find(|l| BotEngine::is_error_or_warn(&l.msg))
        .map(|l| json!({ "hora": l.hora, "cuenta": l.cuenta, "msg": l.msg }))
        .or_else(|| read_last_file_error(&eng.error_log_path()));

    if fast {
        let mut insts: Vec<Value> = st
            .accounts
            .values()
            .map(|a| {
                let mut rt = st.runtime.get(&a.id).cloned().unwrap_or_default();
                let shield_until = rt.shield_until;
                let shield_expires_at = shield_until.and_then(|ts| {
                    Local
                        .timestamp_opt(ts, 0)
                        .single()
                        .map(|dt| dt.format("%d/%m %H:%M").to_string())
                });
                if let Some(until) = shield_until {
                    let left = (until - now).max(0);
                    rt.shield_hours = Some(left as f64 / 3600.0);
                    rt.shield = format!("{:02}:{:02}:{:02}", left / 3600, left / 60 % 60, left % 60);
                }
                let mut rt_val = serde_json::to_value(&rt).unwrap_or_else(|_| json!({}));
                if let Some(obj) = rt_val.as_object_mut() {
                    obj.insert("shield_until".into(), json!(shield_until));
                    obj.insert("shield_expires_at".into(), json!(shield_expires_at));
                }
                let acc_last_error = st
                    .logs
                    .iter()
                    .find(|l| l.cuenta == a.nombre && BotEngine::is_error_or_warn(&l.msg))
                    .map(|l| json!({ "hora": l.hora, "cuenta": l.cuenta, "msg": l.msg }));
                json!({
                    "id": a.id,
                    "puerto": a.puerto,
                    "corriendo": a.corriendo,
                    "modo": a.modo,
                    "rol": a.rol,
                    "collective_id": a.collective_id,
                    "server_id": a.server_id,
                    "perfil_actualizado_en": a.perfil_actualizado_en,
                    "runtime": rt_val,
                    "last_error": acc_last_error,
                })
            })
            .collect();
        insts.sort_by_key(|v| v["puerto"].as_u64().unwrap_or(0));
        let logs: Vec<_> = st.logs.iter().take(50).cloned().collect();
        return Json(json!({
            "rapido": true,
            "hallazgos": st.collectives.keys().map(|id|(id,st.entities.list(id,now))).collect::<std::collections::HashMap<_,_>>(),
            "svs_calendario":murderbot_core::operations::current(),
            "uptime_seg": (now - st.started_at).max(0),
            "config": {
                "intervalo_segundos": st.config.intervalo_segundos,
                "svs": st.config.svs,
                "idioma_juego": st.config.idioma_juego,
                "dry_run": st.config.dry_run,
            },
            "instancias": insts,
            "registro": logs,
            "last_error": last_error,
        }));
    }

    let mut insts: Vec<Value> = st
        .accounts
        .values()
        .map(|a| {
            let mut rt = st.runtime.get(&a.id).cloned().unwrap_or_default();
            let shield_until = rt.shield_until;
            let shield_expires_at = shield_until.and_then(|ts| {
                Local
                    .timestamp_opt(ts, 0)
                    .single()
                    .map(|dt| dt.format("%d/%m %H:%M").to_string())
            });
            if let Some(until) = shield_until {
                let left = (until - now).max(0);
                rt.shield_hours = Some(left as f64 / 3600.0);
                rt.shield = format!("{:02}:{:02}:{:02}", left / 3600, left / 60 % 60, left % 60);
            }
            let mut rt_val = serde_json::to_value(&rt).unwrap_or_else(|_| json!({}));
            if let Some(obj) = rt_val.as_object_mut() {
                obj.insert("shield_until".into(), json!(shield_until));
                obj.insert("shield_expires_at".into(), json!(shield_expires_at));
            }
            let acc_last_error = st
                .logs
                .iter()
                .find(|l| l.cuenta == a.nombre && BotEngine::is_error_or_warn(&l.msg))
                .map(|l| json!({ "hora": l.hora, "cuenta": l.cuenta, "msg": l.msg }));
            let resumen_jefes =
                collectives::summarize_instance_boss_selection_es(a, &st.config.catalogo_jefes);
            let resumen_jefes_unirse = collectives::summarize_instance_boss_list_es(
                a,
                &st.config.catalogo_jefes,
                BossListKind::Unirse,
            );
            let resumen_jefes_setter = collectives::summarize_instance_boss_list_es(
                a,
                &st.config.catalogo_jefes,
                BossListKind::Autosetter,
            );
            let resumen_recoleccion = a.tareas.recolectar.summarize_es();
            json!({
                "config": a,
                "runtime": rt_val,
                "last_error": acc_last_error,
                "resumen_jefes": resumen_jefes,
                "resumen_jefes_unirse": resumen_jefes_unirse,
                "resumen_jefes_setter": resumen_jefes_setter,
                "resumen_recoleccion": resumen_recoleccion,
            })
        })
        .collect();
    insts.sort_by_key(|v| v["config"]["puerto"].as_u64().unwrap_or(0));
    let logs: Vec<_> = st.logs.iter().take(120).cloned().collect();
    let mut colectivos: Vec<Value> = st
        .collectives
        .values()
        .map(|c| {
            let queue = st.queues.list_prioritized(c);
            let prio = st.queues.is_priority_active(&c.id, now);
            let mut cv = serde_json::to_value(c).unwrap_or_else(|_| json!({}));
            if let Some(obj) = cv.as_object_mut() {
                obj.insert("key_configured".into(), json!(!c.key.trim().is_empty()));
                obj.insert("key_stale".into(), json!(collectives::is_key_stale(c)));
                obj.insert("resumen_seleccion".into(), json!(collectives::summarize_selection_es(c)));
                obj.insert("key".into(), json!("")); // Never echo raw collective key in GET /api/estado
            }
            json!({
                "config": cv,
                "buscadora":murderbot_core::setter_route::scout(&st.accounts,c).map(|a|&a.nombre),
                "cola": queue,
                "cola_prueba": if st.config.dry_run {st.dry_queues.list_prioritized(c)}else{Vec::new()},
                "entidades": st.entities.list(&c.id,now),
                "prioridad_activa": prio,
            })
        })
        .collect();
    colectivos.sort_by(|a, b| {
        a["config"]["id"]
            .as_str()
            .unwrap_or("")
            .cmp(b["config"]["id"].as_str().unwrap_or(""))
    });
    let catalogo_jefes: Vec<&str> = i18n::ALL_BOSSES.iter().map(|(k, _)| *k).collect();
    let catalogo_mercado_negro: Vec<Value> = BLACK_MARKET_CATALOG
        .iter()
        .map(|&(id, nombre_es, categoria, gemas)| {
            json!({
                "id": id,
                "nombre_es": nombre_es,
                "categoria": categoria,
                "suele_costar_gemas": gemas,
            })
        })
        .collect();
    let preestablecida = preset_payload_json(
        &st.seleccion_jefes_preestablecida,
        &st.config.catalogo_jefes,
        &st.config.catalogo_entidades,
    );
    Json(json!({
        "engine": "Rust (Tokio + Native ADB TCP)",
        "svs_calendario":murderbot_core::operations::current(),
            "uptime_seg": (now - st.started_at).max(0),
        "config": st.config,
        "instancias": insts,
        "colectivos": colectivos,
        "catalogo_jefes": catalogo_jefes,
        "catalogo_jefes_detalle": st.config.catalogo_jefes,
        "catalogo_entidades": st.config.catalogo_entidades,
        "catalogo_mercado_negro": catalogo_mercado_negro,
        "seleccion_jefes_preestablecida": preestablecida,
        "registro": logs,
        "last_error": last_error,
    }))
}

async fn api_config(State(eng): State<BotEngine>, Json(mut cfg): Json<GlobalConfig>) -> Json<Value> {
    {
        let mut st = eng.state.write().await;
        // Preserve customized boss & entity catalogs when general config form saves without catalog edits
        if cfg.catalogo_jefes == murderbot_core::models::default_boss_catalog()
            && !st.config.catalogo_jefes.is_empty()
        {
            cfg.catalogo_jefes = st.config.catalogo_jefes.clone();
        }
        if cfg.catalogo_entidades == murderbot_core::models::default_entity_catalog()
            && !st.config.catalogo_entidades.is_empty()
        {
            cfg.catalogo_entidades = st.config.catalogo_entidades.clone();
        }
        st.config = cfg.clone();
    }
    eng.save_store().await;
    eng.log(
        "SISTEMA",
        format!(
            "🛡 Config guardada (intervalo {}s · SvS={} · {} · {})",
            cfg.intervalo_segundos,
            if cfg.svs { "ON" } else { "OFF" },
            cfg.idioma_juego,
            if cfg.dry_run { "DRY-RUN" } else { "LIVE" }
        ),
    )
    .await;
    Json(json!({ "ok": true }))
}

async fn api_todas(
    State(eng): State<BotEngine>,
    AxPath(accion): AxPath<String>,
) -> (StatusCode, Json<Value>) {
    if accion != "iniciar" && accion != "detener" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Acción no válida (usa iniciar o detener)" })),
        );
    }
    let run = accion == "iniciar";
    let now = Local::now().timestamp();
    {
        let mut st = eng.state.write().await;
        let ids: Vec<String> = st.accounts.keys().cloned().collect();
        for id in ids {
            if let Some(a) = st.accounts.get_mut(&id) {
                a.corriendo = run;
            }
            if let Some(r) = st.runtime.get_mut(&id) {
                r.desconectada = false;
                r.estado = if run { "Corriendo".into() } else { "Detenido".into() };
                r.started_at = if run { Some(now) } else { None };
                if !run {
                    r.activo_seg = 0;
                }
            }
        }
    }
    eng.save_store().await;
    eng.log(
        "SISTEMA",
        if run { "▶ Iniciadas todas las cuentas" } else { "■ Detenidas todas las cuentas" },
    )
    .await;
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn api_accion(
    State(eng): State<BotEngine>,
    AxPath((accion, id)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    if accion != "iniciar" && accion != "detener" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Acción no válida (usa iniciar o detener)" })),
        );
    }
    let run = accion == "iniciar";
    let now = Local::now().timestamp();
    let nombre = {
        let mut st = eng.state.write().await;
        let Some(n) = st.accounts.get(&id).map(|a| a.nombre.clone()) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Cuenta no encontrada" })),
            );
        };
        if let Some(a) = st.accounts.get_mut(&id) {
            a.corriendo = run;
        }
        if let Some(r) = st.runtime.get_mut(&id) {
            r.desconectada = false;
            r.estado = if run { "Corriendo".into() } else { "Detenido".into() };
            r.started_at = if run { Some(now) } else { None };
            if !run {
                r.activo_seg = 0;
            }
        }
        n
    };
    eng.save_store().await;
    eng.log(&nombre, if run { "▶ Iniciada" } else { "■ Detenida" }).await;
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn api_modo(
    State(eng): State<BotEngine>,
    AxPath((id, modo)): AxPath<(String, String)>,
) -> Json<Value> {
    let nombre = {
        let mut st = eng.state.write().await;
        let Some(a) = st.accounts.get_mut(&id) else {
            return Json(json!({ "ok": false }));
        };
        a.modo = modo.clone();
        a.tareas.rally.activa = modo == "rally" || modo == "jefes";
        a.tareas.recolectar.activa = modo == "recolectar";
        a.tareas.boss_hunt.activa = modo == "jefes";
        a.nombre.clone()
    };
    eng.save_store().await;
    eng.log(&nombre, format!("✔ Modo cambiado a '{}'", modo)).await;
    Json(json!({ "ok": true }))
}

async fn api_rol(
    State(eng): State<BotEngine>,
    AxPath((id, rol)): AxPath<(String, String)>,
) -> Json<Value> {
    let role = match rol.as_str() {
        "main" => RoleProfile::Main,
        "rally_setter" => RoleProfile::RallySetter,
        "farm" => RoleProfile::Farm,
        "gatherer" => RoleProfile::Gatherer,
        "trainer" => RoleProfile::Trainer,
        _ => RoleProfile::Custom,
    };
    let nombre = {
        let mut st = eng.state.write().await;
        let Some(a) = st.accounts.get_mut(&id) else {
            return Json(json!({ "ok": false }));
        };
        a.apply_role_preset(role);
        a.nombre.clone()
    };
    eng.save_store().await;
    eng.log(&nombre, format!("✔ Rol aplicado: {}", rol)).await;
    Json(json!({ "ok": true }))
}

async fn api_autojoin(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(enabled): Json<bool>,
) -> Json<Value> {
    {
        let mut st = eng.state.write().await;
        let Some(a) = st.accounts.get_mut(&id) else {
            return Json(json!({ "ok": false }));
        };
        a.tareas.rally.use_builtin_autojoin = enabled;
        a.tareas.rally.autojoin_disabled_at = None;
    }
    Json(json!({ "ok": eng.persist_store().await.is_ok() }))
}

#[derive(Deserialize)]
struct OperationRequest {
    permitir_t1:Option<bool>,
    permitir_tropas:Option<bool>,
    plan:murderbot_core::operations::Plan,
    preset:Option<u8>,
}
async fn api_ops(State(eng):State<BotEngine>,AxPath(id):AxPath<String>,Json(req):Json<OperationRequest>)->Json<Value>{
    if !req.plan.valid() || req.preset.is_some_and(|v|!(1..=8).contains(&v)){
        return Json(json!({"ok":false,"error":"Comprueba generales, cantidad, nivel, coordenadas y límite de oro."}))
    }
    {
        let mut st=eng.state.write().await;
        let Some(a)=st.accounts.get_mut(&id) else{return Json(json!({"ok":false,"error":"Cuenta desconocida"}))};
        if a.corriendo{return Json(json!({"ok":false,"error":"Pausa la cuenta antes de cambiar estas operaciones"}))}
        if let Some(v)=req.permitir_t1{a.capabilities.iniciar_rally_t1=v;}
        if let Some(v)=req.permitir_tropas{a.capabilities.iniciar_rally_tropas=v;}
        a.tareas.operaciones=req.plan;
        if let Some(n)=req.preset {a.tareas.boss_hunt.preset=n;}
        a.touch_profile_saved_at();
    }
    if eng.persist_store().await.is_err(){return Json(json!({"ok":false,"error":"No se pudo guardar en disco"}))}
    Json(json!({"ok":true}))
}

async fn api_tareas(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(tareas): Json<AccountTasks>,
) -> Json<Value> {
    let nombre = {
        let mut st = eng.state.write().await;
        let Some(a) = st.accounts.get_mut(&id) else {
            return Json(json!({ "ok": false }));
        };
        // Only the dedicated switch can restore native mode after a renewal.
        let mut tareas = tareas;
        tareas.operaciones=a.tareas.operaciones.clone();
        if tareas.boss_hunt.zona_busqueda.as_ref().is_some_and(|z| !z.valid()) {
            return Json(json!({"ok":false,"error":"Zona de búsqueda inválida"}));
        }
        tareas.operaciones.buscar=tareas.boss_hunt.activa;
        tareas.escudo.sanitize();
        tareas.rally.sanitize();
        tareas.boss_hunt.sanitize();
        tareas.recolectar.sanitize();
        tareas.mercado.sanitize();
        if !tareas.mercado.compras_activas {
            tareas.mercado.activa = false;
        }
        tareas.rally.use_builtin_autojoin = a.tareas.rally.use_builtin_autojoin;
        tareas.rally.autojoin_disabled_at = a.tareas.rally.autojoin_disabled_at;
        tareas.boss_hunt.avisos_vikingos = a.tareas.boss_hunt.avisos_vikingos;
        tareas.boss_hunt.formaciones = a.tareas.boss_hunt.formaciones.clone();
        tareas.boss_hunt.pan_automatico = a.tareas.boss_hunt.pan_automatico.clone();
        tareas.boss_hunt.maximos_marcha=a.tareas.boss_hunt.maximos_marcha.clone();
        if tareas.boss_hunt.tropas_matar.is_empty() && !a.tareas.boss_hunt.tropas_matar.is_empty() {
            tareas.boss_hunt.tropas_matar = a.tareas.boss_hunt.tropas_matar.clone();
        }
        a.tareas = tareas;
        a.touch_profile_saved_at();
        a.nombre.clone()
    };
    eng.save_store().await;
    eng.log(&nombre, "✔ Ajustes guardados").await;
    Json(json!({ "ok": true }))
}

async fn api_aplicar_granjas(
    State(eng): State<BotEngine>,
    Json(tpl): Json<RallyTask>,
) -> Json<Value> {
    let count = {
        let mut st = eng.state.write().await;
        let mut n = 0usize;
        for acc in st.accounts.values_mut() {
            if acc.rol == RoleProfile::Farm {
                acc.tareas.rally = RallyTask {
                    activa: true,
                    use_builtin_autojoin: acc.tareas.rally.use_builtin_autojoin,
                    autojoin_disabled_at: acc.tareas.rally.autojoin_disabled_at,
                    rallies: acc.tareas.rally.rallies.clone(),
                    ..tpl.clone()
                };
                acc.tareas.rally.sanitize();
                n += 1;
            }
        }
        n
    };
    eng.save_store().await;
    eng.log("SISTEMA", format!("✔ Plantilla de rallies aplicada a {} granja(s)", count)).await;
    Json(json!({ "ok": true, "updated": count }))
}

async fn api_probar(State(eng): State<BotEngine>, AxPath(id): AxPath<String>) -> Json<Value> {
    match eng.probe_account(&id).await {
        Ok((frame, _)) => {
            let nombre = {
                let st = eng.state.read().await;
                st.accounts.get(&id).map(|a| a.nombre.clone()).unwrap_or(id)
            };
            eng.log(
                &nombre,
                format!("✔ Conexión ADB TCP OK ({}x{})", frame.width, frame.height),
            )
            .await;
            Json(json!({ "ok": true }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn api_shields(State(eng): State<BotEngine>, AxPath(id): AxPath<String>) -> Json<Value> {
    let ids = if id == "all" {
        eng.state.read().await.accounts.keys().cloned().collect::<Vec<_>>()
    } else {
        vec![id]
    };
    let total = ids.len();
    let mut verified = 0;
    for batch in ids.chunks(3) {
        let mut jobs = tokio::task::JoinSet::new();
        for id in batch.iter().cloned() {
            let engine = eng.clone();
            jobs.spawn(async move { engine.scan_shield(&id).await });
        }
        while let Some(result) = jobs.join_next().await {
            if matches!(result, Ok(true)) { verified += 1 }
        }
    }
    Json(json!({ "verified": verified, "total": total }))
}

async fn api_emergencia_burbuja(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> (StatusCode, Json<Value>) {
    match eng.reactivate_shield(&id).await {
        Ok(msg) => (StatusCode::OK, Json(json!({ "ok": true, "message": msg }))),
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.contains("Cuenta no encontrada") {
                StatusCode::NOT_FOUND
            } else if msg.contains("DRY-RUN") {
                StatusCode::CONFLICT
            } else {
                StatusCode::BAD_GATEWAY
            };
            (status, Json(json!({ "ok": false, "error": msg })))
        }
    }
}

async fn api_emergencia_reintentar(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> (StatusCode, Json<Value>) {
    if id == "all" {
        let ids: Vec<String> = eng.state.read().await.accounts.keys().cloned().collect();
        let total = ids.len();
        let mut recovered = 0usize;
        let mut errors: Vec<String> = Vec::new();
        for batch in ids.chunks(3) {
            let mut jobs = tokio::task::JoinSet::new();
            for acc_id in batch.iter().cloned() {
                let engine = eng.clone();
                jobs.spawn(async move { engine.retry_after_error(&acc_id).await });
            }
            while let Some(res) = jobs.join_next().await {
                match res {
                    Ok(Ok(_)) => recovered += 1,
                    Ok(Err(e)) => errors.push(e.to_string()),
                    Err(e) => errors.push(e.to_string()),
                }
            }
        }
        let ok = errors.is_empty();
        let message = format!("Reintento completado: {recovered}/{total} cuentas respondieron bien");
        return (
            StatusCode::OK,
            Json(json!({
                "ok": ok,
                "recovered": recovered,
                "total": total,
                "message": message,
                "errors": errors,
            })),
        );
    }

    match eng.retry_after_error(&id).await {
        Ok(msg) => (StatusCode::OK, Json(json!({ "ok": true, "message": msg }))),
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.contains("Cuenta no encontrada") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_GATEWAY
            };
            (status, Json(json!({ "ok": false, "error": msg })))
        }
    }
}

async fn api_detectar(State(eng): State<BotEngine>) -> Json<Value> {
    let added = eng.sync_active_instances().await;
    let insts = murderbot_adb::discover_bluestacks(None, true);
    let eng_c = eng.clone();
    tokio::spawn(async move {
        eng_c.refresh_all_parallel().await;
    });
    Json(json!({ "ok": true, "added": added, "instancias": insts }))
}

#[derive(Deserialize)]
struct AddReq {
    nombre: String,
    puerto: u16,
}

async fn api_agregar(State(eng): State<BotEngine>, Json(req): Json<AddReq>) -> Json<Value> {
    let id = format!("bs_{}", req.puerto);
    {
        let mut st = eng.state.write().await;
        let mut acc = AccountConfig {
            id: id.clone(),
            nombre: req.nombre.clone(),
            device: format!("127.0.0.1:{}", req.puerto),
            puerto: req.puerto,
            rol: RoleProfile::Farm,
            evony_pkg: "com.topgamesinc.evony".into(),
            width: 540,
            height: 960,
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
        acc.apply_role_preset(RoleProfile::Farm);
        st.accounts.insert(id.clone(), acc);
        st.runtime.entry(id).or_default();
    }
    eng.save_store().await;
    eng.log(&req.nombre, format!("✔ Cuenta agregada (puerto {})", req.puerto)).await;
    Json(json!({ "ok": true }))
}

async fn api_borrar(State(eng): State<BotEngine>, AxPath(id): AxPath<String>) -> Json<Value> {
    {
        let mut st = eng.state.write().await;
        st.accounts.remove(&id);
        st.runtime.remove(&id);
    }
    eng.save_store().await;
    Json(json!({ "ok": true }))
}

async fn api_colectivos_list(State(eng): State<BotEngine>) -> Json<Value> {
    let st = eng.state.read().await;
    let now = Local::now().timestamp();
    let mut items: Vec<Value> = st
        .collectives
        .values()
        .map(|c| {
            let mut cv = serde_json::to_value(c).unwrap_or_else(|_| json!({}));
            if let Some(obj) = cv.as_object_mut() {
                obj.insert("key_configured".into(), json!(!c.key.trim().is_empty()));
                obj.insert("key".into(), json!(""));
            }
            let members: Vec<Value> = st
                .accounts
                .values()
                .filter(|a| a.collective_id.as_deref() == Some(c.id.as_str()))
                .map(|a| {
                    let valid = collectives::validate_membership(a, &st.collectives);
                    json!({
                        "id": a.id,
                        "nombre": a.nombre,
                        "rally_role": a.rally_role,
                        "server_id": a.server_id,
                        "valido": valid.is_ok(),
                        "error": valid.err().map(|e| e.to_string()),
                    })
                })
                .collect();
            json!({
                "config": cv,
                "miembros": members,
                "cola": st.queues.list(&c.id),
                "prioridad_activa": st.queues.is_priority_active(&c.id, now),
            })
        })
        .collect();
    items.sort_by(|a, b| {
        a["config"]["id"]
            .as_str()
            .unwrap_or("")
            .cmp(b["config"]["id"].as_str().unwrap_or(""))
    });
    Json(json!({ "ok": true, "colectivos": items }))
}

async fn api_colectivos_upsert(
    State(eng): State<BotEngine>,
    Json(mut col): Json<CollectiveConfig>,
) -> (StatusCode, Json<Value>) {
    col.id = col.id.trim().to_string();
    col.server_id = col.server_id.trim().to_string();
    col.key = col.key.trim().to_string();
    col.sanitize();
    if col.id.is_empty() || col.server_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "id y server_id son obligatorios para crear/editar un colectivo" })),
        );
    }
    {
        let mut st = eng.state.write().await;
        // Preserve existing local key & boss selection if editing metadata without replacing them.
        if let Some(prev) = st.collectives.get(&col.id) {
            if col.key.is_empty() {
                col.key = prev.key.clone();
                col.key_fingerprint = prev.key_fingerprint.clone();
            } else if col.key != prev.key {
                col.key_fingerprint = collectives::compute_config_fingerprint(&col);
            }
        } else if !col.key.is_empty() {
            col.key_fingerprint = collectives::compute_config_fingerprint(&col);
        }
        if col.key.is_empty() {
            let (gen_key, fp) = collectives::generate_collective_key(&col);
            col.key = gen_key;
            col.key_fingerprint = fp;
        }
        st.collectives.insert(col.id.clone(), col.clone());
    }
    eng.save_store().await;
    let stale = collectives::is_key_stale(&col);
    eng.log(
        "COLECTIVOS",
        format!(
            "✔ Colectivo '{}' guardado · servidor={} · rango_superior={} ({}-{}, {}m, 1_tropa={}){}",
            col.id,
            col.server_id,
            if col.high_tier.activo { "ON" } else { "OFF" },
            col.high_tier.nivel_min,
            col.high_tier.nivel_max,
            col.high_tier.rally_minutos,
            col.high_tier.setter_una_tropa,
            if stale { " · ⚠ clave desactualizada (regenerar recomendada)" } else { "" }
        ),
    )
    .await;
    (StatusCode::OK, Json(json!({ "ok": true, "id": col.id, "key_stale": stale })))
}

#[derive(Deserialize, Default)]
struct GenerarClaveReq {
    #[serde(default)]
    sincronizar_instancias: bool,
}

/// ESB-style local key generator/regenerator per collective (server + boss selection fingerprint + OS CSPRNG).
/// Invalidates any previous key; returns the key ONLY to the local panel response (never logged or echoed in GET).
async fn api_colectivos_generar_clave(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<GenerarClaveReq>,
) -> (StatusCode, Json<Value>) {
    let (new_key, fp, srv, synced) = {
        let mut st = eng.state.write().await;
        let Some(col) = st.collectives.get_mut(&id) else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo no encontrado" })));
        };
        let (k, fp) = collectives::generate_collective_key(col);
        col.key = k.clone();
        col.key_fingerprint = fp.clone();
        let srv = col.server_id.clone();
        let mut synced = 0usize;
        if req.sincronizar_instancias {
            for acc in st.accounts.values_mut() {
                if acc.collective_id.as_deref() == Some(id.as_str())
                    && collectives::servers_match(&acc.server_id, &srv)
                {
                    acc.collective_key = k.clone();
                    synced += 1;
                }
            }
        }
        (k, fp, srv, synced)
    };
    eng.save_store().await;
    eng.log(
        "COLECTIVOS",
        format!(
            "✔ Nueva clave local generada para colectivo '{id}' (servidor {srv}, huella {fp}) · clave anterior invalidada · instancias sincronizadas={synced}"
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "id": id,
            "key": new_key,
            "key_fingerprint": fp,
            "sincronizadas": synced,
            "aviso": "Clave local generada (la anterior quedó invalidada). Se guarda solo en este PC.",
        })),
    )
}

#[derive(Deserialize)]
struct SeleccionReq {
    seleccion_jefes: BossSelectionConfig,
    #[serde(default)]
    margen_seguridad_pct: Option<f64>,
    #[serde(default)]
    alianza_poder_estimado_m: Option<f64>,
    #[serde(default)]
    confirmar_t1_alianza: Option<bool>,
}

async fn api_colectivos_seleccion(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<SeleccionReq>,
) -> (StatusCode, Json<Value>) {
    let (resumen, stale) = {
        let mut st = eng.state.write().await;
        let Some(col) = st.collectives.get_mut(&id) else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo no encontrado" })));
        };
        col.seleccion_jefes = req.seleccion_jefes;
        if let Some(m) = req.margen_seguridad_pct {
            col.margen_seguridad_pct = m.clamp(0.0, 200.0);
        }
        if let Some(ap) = req.alianza_poder_estimado_m {
            col.high_tier.alianza_poder_estimado_m = ap.max(0.0);
        }
        if let Some(cf) = req.confirmar_t1_alianza {
            col.high_tier.confirmar_t1_alianza = cf;
        }
        (collectives::summarize_selection_es(col), collectives::is_key_stale(col))
    };
    eng.save_store().await;
    eng.log(
        "COLECTIVOS",
        format!(
            "✔ Selección/prioridad de jefes guardada en '{id}': {resumen}{}",
            if stale { " · ⚠ cambió la selección, puedes regenerar la clave si deseas invalidar la anterior" } else { "" }
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "resumen": resumen, "key_stale": stale })),
    )
}

async fn api_colectivos_copiar_seleccion(
    State(eng): State<BotEngine>,
    AxPath((from_id, to_id)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    if from_id == to_id {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "Origen y destino son el mismo colectivo" })));
    }
    let (resumen, stale) = {
        let mut st = eng.state.write().await;
        let Some(src) = st.collectives.get(&from_id).cloned() else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo origen no encontrado" })));
        };
        let Some(dst) = st.collectives.get_mut(&to_id) else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo destino no encontrado" })));
        };
        dst.seleccion_jefes = src.seleccion_jefes;
        dst.margen_seguridad_pct = src.margen_seguridad_pct;
        dst.poder_jefes_m = src.poder_jefes_m;
        (collectives::summarize_selection_es(dst), collectives::is_key_stale(dst))
    };
    eng.save_store().await;
    eng.log("COLECTIVOS", format!("✔ Selección de jefes copiada de '{from_id}' a '{to_id}' (claves y servidor intactos)")).await;
    (StatusCode::OK, Json(json!({ "ok": true, "resumen": resumen, "key_stale": stale })))
}

async fn api_colectivos_delete(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> Json<Value> {
    {
        let mut st = eng.state.write().await;
        st.collectives.remove(&id);
        st.queues.clear(&id);
    }
    eng.save_store().await;
    eng.log("COLECTIVOS", format!("Colectivo '{}' eliminado", id)).await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct EmergenciaReq {
    parada_emergencia: bool,
}

async fn api_colectivos_emergencia(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<EmergenciaReq>,
) -> (StatusCode, Json<Value>) {
    {
        let mut st = eng.state.write().await;
        let Some(col) = st.collectives.get_mut(&id) else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo no encontrado" })));
        };
        col.parada_emergencia = req.parada_emergencia;
    }
    eng.save_store().await;
    eng.log(
        "COLECTIVOS",
        if req.parada_emergencia {
            format!("❌ PARADA DE EMERGENCIA activada en colectivo '{id}'")
        } else {
            format!("✔ Parada de emergencia levantada en colectivo '{id}'")
        },
    )
    .await;
    (StatusCode::OK, Json(json!({ "ok": true, "parada_emergencia": req.parada_emergencia })))
}

#[derive(Deserialize)]
struct InstanceRoleReq {
    #[serde(default)]
    zona_busqueda: Option<murderbot_core::models::SearchZone>,
    #[serde(default)]
    rally_role: Option<String>,
    #[serde(default)]
    buscar_jefes: Option<bool>,
    #[serde(default)]
    iniciar_rally_t1: Option<bool>,
    #[serde(default)]
    iniciar_rally_tropas: Option<bool>,
    #[serde(default)]
    unirse_rapido: Option<bool>,
    #[serde(default)]
    desactivada: Option<bool>,
    #[serde(default)]
    general_t1: Option<String>,
    #[serde(default)]
    preset_t1: Option<Option<u8>>,
    #[serde(default)]
    preset_tropas: Option<Option<u8>>,
    #[serde(default)]
    poder_marcha_m: Option<f64>,
    #[serde(default)]
    poder_presets_m: Option<std::collections::HashMap<u8, f64>>,
    #[serde(default)]
    collective_id: Option<String>,
    #[serde(default)]
    collective_key: Option<String>,
    #[serde(default)]
    server_id: Option<String>,
    #[serde(default)]
    general_principal_union: Option<String>,
    #[serde(default)]
    general_asistente_union: Option<String>,
    #[serde(default)]
    fallback_sin_general: Option<String>,
}

async fn api_instancia_rol(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<InstanceRoleReq>,
) -> (StatusCode, Json<Value>) {
    if req.zona_busqueda.as_ref().is_some_and(|zone|!zone.valid()) {
        return (StatusCode::BAD_REQUEST, Json(json!({"ok":false,"error":"Centro o radio de búsqueda no válido"})));
    }
    let has_cap_fields = req.buscar_jefes.is_some()
        || req.iniciar_rally_t1.is_some()
        || req.iniciar_rally_tropas.is_some()
        || req.unirse_rapido.is_some()
        || req.desactivada.is_some()
        || req.general_t1.is_some()
        || req.preset_t1.is_some()
        || req.preset_tropas.is_some()
        || req.poder_marcha_m.is_some()
        || req.poder_presets_m.is_some();

    let legacy_role = match req.rally_role.as_deref() {
        Some(s) if !s.trim().is_empty() => match InstanceRole::from_str_opt(s) {
            Some(r) => Some(r),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": "Rol inválido (usa scout, setter, joiner o disabled)" })),
                );
            }
        },
        _ => None,
    };

    let (nombre, caps, role, chosen_col_id, validation_err) = {
        let mut st = eng.state.write().await;
        // Resolve selected collective (supports "239"/"srv239", "397"/"srv397", or "" for Sin colectivo)
        // and auto-applies the local PC-only collective key & server_id when not explicitly overridden.
        let resolved_col_info: Option<(String, String, String)> = match req.collective_id.as_deref() {
            Some(raw) => {
                let t = raw.trim();
                if t.is_empty() {
                    None
                } else if let Some(c) = st.collectives.get(t) {
                    Some((c.id.clone(), c.server_id.clone(), c.key.clone()))
                } else if let Some(c) = st.collectives.values().find(|c| c.server_id.eq_ignore_ascii_case(t)) {
                    Some((c.id.clone(), c.server_id.clone(), c.key.clone()))
                } else {
                    Some((t.to_string(), String::new(), String::new()))
                }
            }
            None => None,
        };
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Cuenta no encontrada" })));
        };
        if has_cap_fields {
            if let Some(zone)=req.zona_busqueda {
                acc.tareas.boss_hunt.zona_busqueda=Some(zone);
                if let Some(enabled)=req.buscar_jefes {
                    acc.tareas.operaciones.buscar=enabled;
                    acc.tareas.boss_hunt.activa=enabled;
                }
            }
            if let Some(v) = req.buscar_jefes { acc.capabilities.buscar_jefes = v; }
            if let Some(v) = req.iniciar_rally_t1 { acc.capabilities.iniciar_rally_t1 = v; }
            if let Some(v) = req.iniciar_rally_tropas { acc.capabilities.iniciar_rally_tropas = v; }
            if let Some(v) = req.unirse_rapido { acc.capabilities.unirse_rapido = v; }
            if let Some(v) = req.desactivada { acc.capabilities.desactivada = v; }
            if let Some(g) = req.general_t1 { acc.capabilities.general_t1 = g.trim().to_string(); }
            if let Some(p1) = req.preset_t1 { acc.capabilities.preset_t1 = p1.map(|n| n.clamp(1, 8)); }
            if let Some(pt) = req.preset_tropas { acc.capabilities.preset_tropas = pt.map(|n| n.clamp(1, 8)); }
            if let Some(pm) = req.poder_marcha_m { acc.capabilities.poder_marcha_m = pm.max(0.0); }
            if let Some(pp) = req.poder_presets_m { acc.capabilities.poder_presets_m = pp; }
            acc.rally_role = acc.capabilities.summary_role();
        } else if let Some(r) = legacy_role {
            acc.capabilities = InstanceCapabilities::from_legacy_role(&r);
            acc.rally_role = r;
        }
        if let Some(raw_cid) = req.collective_id {
            let trimmed = raw_cid.trim();
            if trimmed.is_empty() {
                // Explicitly "En blanco / Sin colectivo": clear collective binding cleanly without touching bubble/independent tasks.
                acc.collective_id = None;
                acc.tareas.boss_hunt.avisos_vikingos.colectivo = false;
                acc.server_id.clear();
                acc.collective_key.clear();
            } else if let Some((cid, srv, local_key)) = resolved_col_info {
                acc.collective_id = Some(cid);
                let explicit_srv = req.server_id.as_deref().map(str::trim).unwrap_or("");
                if !explicit_srv.is_empty() {
                    acc.server_id = explicit_srv.to_string();
                } else if !srv.is_empty() {
                    acc.server_id = srv;
                }
                let explicit_key = req.collective_key.as_deref().map(str::trim).unwrap_or("");
                if !explicit_key.is_empty() {
                    acc.collective_key = explicit_key.to_string();
                } else if !local_key.is_empty() {
                    acc.collective_key = local_key;
                }
            }
        } else {
            if let Some(k) = req.collective_key {
                if !k.trim().is_empty() {
                    acc.collective_key = k.trim().to_string();
                }
            }
            if let Some(s) = req.server_id {
                acc.server_id = s.trim().to_string();
            }
        }
        if let Some(gp) = req.general_principal_union {
            acc.tareas.rally.general_principal_union = gp.trim().to_string();
        }
        if let Some(ga) = req.general_asistente_union {
            acc.tareas.rally.general_asistente_union = ga.trim().to_string();
        }
        if let Some(fb) = req.fallback_sin_general {
            let norm = fb.trim().to_ascii_lowercase();
            acc.tareas.rally.fallback_sin_general = if norm == "favorito" {
                "favorito".into()
            } else {
                "sin_general".into()
            };
        }
        acc.touch_profile_saved_at();
        let cloned = acc.clone();
        // When explicitly "Sin colectivo" (collective_id == None), NO validation error is raised!
        let err = if cloned.collective_id.is_some() {
            collectives::validate_membership(&cloned, &st.collectives).err().map(|e| e.to_string())
        } else {
            None
        };
        if err.is_none() && req.buscar_jefes==Some(true) && cloned.collective_id.is_some()
            && cloned.tareas.operaciones.buscar && cloned.tareas.boss_hunt.zona_busqueda.is_some() && cloned.capabilities.can_scout(){
            for other in st.accounts.values_mut().filter(|a|a.id!=id && a.collective_id==cloned.collective_id && a.server_id==cloned.server_id){
                if other.tareas.operaciones.buscar && other.capabilities.can_scout(){
                    other.tareas.operaciones.buscar=false;
                    other.tareas.boss_hunt.activa=false;
                    other.touch_profile_saved_at();
                }
            }
        }
        (cloned.nombre, cloned.capabilities, cloned.rally_role, cloned.collective_id, err)
    };
    eng.save_store().await;
    let desc = caps.describe_es();
    if let Some(ref e) = validation_err {
        eng.log(&nombre, format!("❌ Funciones=[{desc}] guardadas con validación fallida: {e}")).await;
    } else if chosen_col_id.is_none() {
        eng.log(&nombre, format!("✔ Cuenta configurada como Sin colectivo (en blanco) · funciones=[{desc}] fuera de colas/rallies de colectivo (burbuja y tareas independientes activas)")).await;
    } else {
        eng.log(&nombre, format!("✔ Funciones de rally actualizadas: [{desc}] · colectivo={} (validado)", chosen_col_id.as_deref().unwrap_or(""))).await;
    }
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "rally_role": role,
            "capabilities": caps,
            "descripcion": desc,
            "validacion_error": validation_err,
        })),
    )
}

async fn enqueue_external_boss(
    eng: &BotEngine,
    col_id: &str,
    req: ExternalBossInput,
    source: BossSource,
) -> (StatusCode, Json<Value>) {
    let now = Local::now().timestamp();
    let result = {
        let mut st = eng.state.write().await;
        let Some(col) = st.collectives.get(col_id).cloned() else {
            return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo no encontrado" })));
        };
        if !collectives::keys_match(&req.collective_key, &col.key) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "ok": false, "error": "Clave de colectivo incorrecta" })),
            );
        }
        if source == BossSource::ExternalApi && col.iscout.enabled {
            let provider = LocalIScoutApiProvider;
            let _ = provider.provider_name();
            if let Err(e) = provider.validate_local_config(&col.iscout) {
                return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e })));
            }
        }
        let reporter = req.source_label.as_deref().unwrap_or(match source {
            BossSource::ExternalApi => "API externa",
            BossSource::Manual => "Panel-Manual",
            BossSource::VisualScout => "Scout",
        });
        st.queues.enqueue_with_difficulty(
            &col,
            &req.server_id,
            &req.boss_type,
            req.tier,
            req.difficulty.as_deref(),
            req.x,
            req.y,
            source,
            reporter,
            req.ttl_segundos,
            now,
        )
    };
    match result {
        Ok(item) => {
            eng.log(
                "COLECTIVOS",
                format!(
                    "✔ [colectivo={col_id}] Jefe encolado ({:?}): {} Lv{} en ({},{}) · modo={:?}",
                    item.source, item.boss_type, item.tier, item.x, item.y, item.rally_mode
                ),
            )
            .await;
            (StatusCode::OK, Json(json!({ "ok": true, "boss": item })))
        }
        Err(e) => {
            eng.log("COLECTIVOS", format!("⚠ [colectivo={col_id}] Jefe rechazado: {e}")).await;
            (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e })))
        }
    }
}

async fn api_colectivos_enqueue(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<ExternalBossInput>,
) -> (StatusCode, Json<Value>) {
    enqueue_external_boss(&eng, &id, req, BossSource::Manual).await
}

async fn api_colectivos_iscout_import(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<ExternalBossInput>,
) -> (StatusCode, Json<Value>) {
    enqueue_external_boss(&eng, &id, req, BossSource::ExternalApi).await
}

async fn api_colectivos_clear_queue(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> Json<Value> {
    let removed = eng.state.write().await.queues.clear(&id);
    eng.log("COLECTIVOS", format!("Cola del colectivo '{id}' limpiada ({removed} entradas)")).await;
    Json(json!({ "ok": true, "removed": removed }))
}

async fn api_catalogo_jefes_get(State(eng): State<BotEngine>) -> Json<Value> {
    let cat = eng.state.read().await.config.catalogo_jefes.clone();
    Json(json!({ "ok": true, "catalogo": cat }))
}

async fn api_catalogo_jefes_save(
    State(eng): State<BotEngine>,
    Json(mut entries): Json<Vec<BossCatalogEntry>>,
) -> (StatusCode, Json<Value>) {
    if entries.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "El catálogo de jefes no puede quedar vacío" })),
        );
    }
    for e in &mut entries {
        e.id = e.id.trim().to_ascii_lowercase();
        e.nombre_es = e.nombre_es.trim().to_string();
        if !e.variantes_etiquetas.is_empty() {
            e.max_nivel = (e.variantes_etiquetas.len() as u8).clamp(1, 50);
        } else {
            e.max_nivel = e.max_nivel.clamp(1, 50);
        }
    }
    entries.retain(|e| !e.id.is_empty() && !e.nombre_es.is_empty());
    if entries.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Catálogo sin entradas válidas" })),
        );
    }
    {
        let mut st = eng.state.write().await;
        st.config.catalogo_jefes = entries.clone();
    }
    eng.save_store().await;
    eng.log(
        "COLECTIVOS",
        format!("✔ Catálogo editable de jefes actualizado ({} jefes)", entries.len()),
    )
    .await;
    (StatusCode::OK, Json(json!({ "ok": true, "catalogo": entries })))
}

#[derive(Deserialize, Default)]
struct BossListQuery {
    #[serde(default)]
    lista: Option<String>,
}

fn sanitize_boss_selection(sel: &mut InstanceBossSelection, catalog: &[BossCatalogEntry]) {
    murderbot_core::models::migrate_boss_selection_variants(sel);
    for (k, rule) in &mut sel.reglas {
        let cap = catalog
            .iter()
            .find(|c| c.id.eq_ignore_ascii_case(k))
            .map(|c| {
                if !c.variantes_etiquetas.is_empty() {
                    c.variantes_etiquetas.len() as u8
                } else {
                    c.max_nivel
                }
            })
            .unwrap_or(50)
            .max(1);
        rule.nivel_min = rule.nivel_min.clamp(1, cap);
        rule.nivel_max = rule.nivel_max.clamp(rule.nivel_min, cap);
        rule.niveles_activos.retain(|&n| n >= 1 && n <= cap);
        rule.niveles_activos.sort_unstable();
        rule.niveles_activos.dedup();
        for drule in rule.dificultades.values_mut() {
            drule.nivel_min = drule.nivel_min.clamp(1, cap);
            drule.nivel_max = drule.nivel_max.clamp(drule.nivel_min, cap);
            drule.niveles_activos.retain(|&n| n >= 1 && n <= cap);
            drule.niveles_activos.sort_unstable();
            drule.niveles_activos.dedup();
        }
    }
    let clean_ent: std::collections::HashMap<String, bool> = sel
        .entidades
        .iter()
        .filter_map(|(k, &v)| {
            let nk = k.trim().to_ascii_lowercase();
            if nk.is_empty() {
                None
            } else {
                Some((nk, v))
            }
        })
        .collect();
    sel.entidades = clean_ent;
}

#[derive(Deserialize)]
struct SetterOptions {
    #[serde(default)]
    pan_automatico: Option<bool>,
    #[serde(default)]
    maximo: Option<u32>,
    #[serde(default)]
    avisos_vikingos: Option<murderbot_core::vikings::Destinations>,
    #[serde(default)]
    colectivo_completo: bool,
    #[serde(default)]
    jefe: Option<String>,
    #[serde(default)]
    formacion: Option<murderbot_core::models::SetterFormation>,
    #[serde(default)]
    simular: bool,
}

async fn setter_options(State(eng):State<BotEngine>,AxPath(id):AxPath<String>,Json(req):Json<SetterOptions>)->Json<Value>{
    use murderbot_core::vikings::Destinations;
    let mut st=eng.state.write().await;
    let Some(a)=st.accounts.get(&id) else{return Json(json!({"ok":false,"error":"Cuenta desconocida"}))};
    let cid=a.collective_id.clone().filter(|v|!v.trim().is_empty());
    if req.simular {
        let d=Destinations::for_account(a);
        return Json(json!({"ok":true,"dry_run_only":true,"destinos":d,"avisos":d.label(),
            "formaciones":a.tareas.boss_hunt.formaciones,"buscar":a.capabilities.can_scout(),
            "colectivo_valido":collectives::validate_membership(a,&st.collectives).is_ok()}))
    }
    if req.colectivo_completo && (cid.is_none() || req.jefe.is_some() || req.avisos_vikingos.is_none()) ||
        (cid.is_none() && req.avisos_vikingos.is_some_and(|d|d.colectivo)) {
        return Json(json!({"ok":false,"error":"Selecciona un colectivo válido"}))
    }
    let counter = req.jefe.as_deref().and_then(murderbot_core::models::BossHuntTask::pan_counter);
    if req.pan_automatico.is_some() && counter.is_none() {
        return Json(json!({"ok":false,"error":"Selecciona una variante de Pan"}))
    }
    if let Some(kind) = counter {
        if a.corriendo || req.formacion.as_ref().is_some_and(|f| f.tipo != kind || !f.valid_march()) {
            return Json(json!({"ok":false,"error":format!("Pausa la cuenta y revisa la formación de Pan. Se requiere {kind} T11–T16.")}))
        }
    }
    let slot=req.jefe.as_ref().is_some_and(|b|murderbot_core::models::BossHuntTask::march_slot(b));
    if slot &&
        (a.corriendo || req.formacion.as_ref().is_some_and(|f|!f.valid_march() || !(f.cantidad..=10_000_000).contains(&req.maximo.unwrap_or(f.cantidad)))){
        return Json(json!({"ok":false,"error":"Pausa la cuenta y revisa T11 a T16, generales y cantidades. Base ≤ máximo ≤ 10.000.000"}))
    }
    if req.jefe.as_ref().is_some_and(|b|!murderbot_core::models::BossHuntTask::march_slot(b) && !st.config.catalogo_jefes.iter().any(|entry|&entry.id==b)) ||
       req.formacion.as_ref().is_some_and(|f|(!slot && !f.valid()) || f.principal.trim().is_empty() || req.jefe.is_none()) {
        return Json(json!({"ok":false,"error":"Comprueba el jefe, T10–T16, la cantidad (1–5.000.000) y los generales"}))
    }
    let mut count=0;
    for a in st.accounts.values_mut().filter(|a|a.id==id || (req.colectivo_completo && a.collective_id==cid)){
        let hunt=&mut a.tareas.boss_hunt;
        if let Some(d)=req.avisos_vikingos{hunt.avisos_vikingos=d;}
        if let Some(b)=&req.jefe{
            if slot {
                if let Some(f)=&req.formacion {hunt.maximos_marcha.insert(b.clone(),req.maximo.unwrap_or(f.cantidad));}
                else {hunt.maximos_marcha.remove(b);}
            }
            if req.pan_automatico == Some(true) {
                // Keep the custom formation available when switching back.
                hunt.pan_automatico.insert(b.clone());
            } else {
                hunt.pan_automatico.remove(b);
                if let Some(f)=&req.formacion {hunt.formaciones.insert(b.clone(),f.clone());}
                else {hunt.formaciones.remove(b);}
            }
        }
        a.touch_profile_saved_at();
        count+=1;
    }
    drop(st);
    if eng.persist_store().await.is_err(){return Json(json!({"ok":false,"error":"No se pudo guardar en disco"}))}
    Json(json!({"ok":true,"actualizadas":count}))
}

#[derive(Deserialize)]
struct EntityAction { id:u64, accion:String }

async fn api_entidad(State(eng):State<BotEngine>,AxPath(id):AxPath<String>,Json(req):Json<EntityAction>)->Json<Value>{
    let mut st=eng.state.write().await;
    let group=st.accounts.get(&id).and_then(|a|collectives::validate_membership(a,&st.collectives).ok()).map(|g|g.id.clone());
    let ok=group.is_some_and(|g|st.entities.change(&g,req.id,&id,&req.accion,Local::now().timestamp()));
    Json(json!({"ok":ok}))
}

async fn api_instancia_jefes(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Query(q): Query<BossListQuery>,
    Json(mut sel): Json<InstanceBossSelection>,
) -> (StatusCode, Json<Value>) {
    let target_kind = q.lista.as_deref().and_then(BossListKind::from_str_opt);
    let (acc_name, summary, sum_unirse, sum_setter) = {
        let mut st = eng.state.write().await;
        let catalog = st.config.catalogo_jefes.clone();
        sanitize_boss_selection(&mut sel, &catalog);
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia no encontrada" })),
            );
        };
        acc.migrate_boss_lists();
        match target_kind {
            Some(BossListKind::Unirse) => {
                acc.seleccion_jefes_unirse = sel.clone();
            }
            Some(BossListKind::Autosetter) => {
                acc.seleccion_jefes_setter = sel.clone();
            }
            None => {
                // Backwards-compatible unified save updates both lists
                acc.seleccion_jefes = sel.clone();
                acc.seleccion_jefes_unirse = sel.clone();
                acc.seleccion_jefes_setter = sel.clone();
            }
        }
        let summary = collectives::summarize_instance_boss_selection_es(acc, &catalog);
        let sum_u = collectives::summarize_instance_boss_list_es(acc, &catalog, BossListKind::Unirse);
        let sum_s = collectives::summarize_instance_boss_list_es(acc, &catalog, BossListKind::Autosetter);
        acc.touch_profile_saved_at();
        (acc.nombre.clone(), summary, sum_u, sum_s)
    };
    if eng.persist_store().await.is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"ok":false,"error":"No se pudo guardar en disco. Reintenta."})));
    }
    let lbl = target_kind.map(|k| k.label_es()).unwrap_or("Unirse + Matar en rallies");
    eng.log(&acc_name, format!("✔ Lista de jefes [{lbl}] guardada: {summary}")).await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "lista": q.lista.unwrap_or_else(|| "ambas".into()),
            "resumen_jefes": summary,
            "resumen_jefes_unirse": sum_unirse,
            "resumen_jefes_setter": sum_setter,
            "seleccion_jefes": sel,
        })),
    )
}

#[derive(Deserialize)]
struct CopyBetweenListsReq {
    desde: String,
    hacia: String,
}

async fn api_instancia_copiar_entre_listas(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<CopyBetweenListsReq>,
) -> (StatusCode, Json<Value>) {
    let (Some(src_k), Some(dst_k)) = (
        BossListKind::from_str_opt(&req.desde),
        BossListKind::from_str_opt(&req.hacia),
    ) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Especifica 'desde' y 'hacia' como 'unirse' o 'autosetter'" })),
        );
    };
    if src_k == dst_k {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Lista origen y destino son iguales" })),
        );
    }
    let (acc_name, summary, sum_u, sum_s) = {
        let mut st = eng.state.write().await;
        let catalog = st.config.catalogo_jefes.clone();
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia no encontrada" })),
            );
        };
        acc.migrate_boss_lists();
        let copied = acc.boss_selection_for(src_k).clone();
        *acc.boss_selection_mut(dst_k) = copied;
        let summary = collectives::summarize_instance_boss_selection_es(acc, &catalog);
        let su = collectives::summarize_instance_boss_list_es(acc, &catalog, BossListKind::Unirse);
        let ss = collectives::summarize_instance_boss_list_es(acc, &catalog, BossListKind::Autosetter);
        (acc.nombre.clone(), summary, su, ss)
    };
    eng.save_store().await;
    eng.log(
        &acc_name,
        format!("✔ Lista de jefes copiada de [{}] a [{}]: {summary}", src_k.label_es(), dst_k.label_es()),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "resumen_jefes": summary,
            "resumen_jefes_unirse": sum_u,
            "resumen_jefes_setter": sum_s,
        })),
    )
}

async fn api_instancia_copiar_jefes(
    State(eng): State<BotEngine>,
    AxPath((from_id, to_id)): AxPath<(String, String)>,
    Query(q): Query<BossListQuery>,
) -> (StatusCode, Json<Value>) {
    if from_id == to_id {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Origen y destino son la misma instancia" })),
        );
    }
    let target_kind = q.lista.as_deref().and_then(BossListKind::from_str_opt);
    let (from_name, to_name, summary) = {
        let mut st = eng.state.write().await;
        let catalog = st.config.catalogo_jefes.clone();
        let Some(mut src) = st.accounts.get(&from_id).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia origen no encontrada" })),
            );
        };
        src.migrate_boss_lists();
        let Some(dst) = st.accounts.get_mut(&to_id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia destino no encontrada" })),
            );
        };
        dst.migrate_boss_lists();
        match target_kind {
            Some(BossListKind::Unirse) => {
                dst.seleccion_jefes_unirse = src.seleccion_jefes_unirse.clone();
            }
            Some(BossListKind::Autosetter) => {
                dst.seleccion_jefes_setter = src.seleccion_jefes_setter.clone();
            }
            None => {
                dst.seleccion_jefes = src.seleccion_jefes.clone();
                dst.seleccion_jefes_unirse = src.seleccion_jefes_unirse.clone();
                dst.seleccion_jefes_setter = src.seleccion_jefes_setter.clone();
            }
        }
        let summary = collectives::summarize_instance_boss_selection_es(dst, &catalog);
        (src.nombre, dst.nombre.clone(), summary)
    };
    eng.save_store().await;
    let lbl = target_kind.map(|k| k.label_es()).unwrap_or("Unirse + Autosetter");
    eng.log(
        &to_name,
        format!("✔ Lista de jefes [{lbl}] copiada desde '{from_name}': {summary}"),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "resumen_jefes": summary })),
    )
}

async fn api_instancia_copiar_jefes_colectivo(
    State(eng): State<BotEngine>,
    AxPath((from_id, col_id)): AxPath<(String, String)>,
    Query(q): Query<BossListQuery>,
) -> (StatusCode, Json<Value>) {
    let target_kind = q.lista.as_deref().and_then(BossListKind::from_str_opt);
    let (from_name, count, summary) = {
        let mut st = eng.state.write().await;
        let catalog = st.config.catalogo_jefes.clone();
        if !st.collectives.contains_key(&col_id) {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Colectivo destino no encontrado" })),
            );
        }
        let Some(mut src) = st.accounts.get(&from_id).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia origen no encontrada" })),
            );
        };
        src.migrate_boss_lists();
        let summary = match target_kind {
            Some(k) => collectives::summarize_instance_boss_list_es(&src, &catalog, k),
            None => collectives::summarize_instance_boss_selection_es(&src, &catalog),
        };
        let mut updated = 0usize;
        for acc in st.accounts.values_mut() {
            // Respects "En blanco / Sin colectivo": ONLY accounts assigned to `col_id` are updated!
            if acc.collective_id.as_deref() == Some(col_id.as_str()) && acc.id != from_id {
                acc.migrate_boss_lists();
                match target_kind {
                    Some(BossListKind::Unirse) => {
                        acc.seleccion_jefes_unirse = src.seleccion_jefes_unirse.clone();
                    }
                    Some(BossListKind::Autosetter) => {
                        acc.seleccion_jefes_setter = src.seleccion_jefes_setter.clone();
                    }
                    None => {
                        acc.seleccion_jefes = src.seleccion_jefes.clone();
                        acc.seleccion_jefes_unirse = src.seleccion_jefes_unirse.clone();
                        acc.seleccion_jefes_setter = src.seleccion_jefes_setter.clone();
                    }
                }
                updated += 1;
            }
        }
        (src.nombre, updated, summary)
    };
    eng.save_store().await;
    let lbl = target_kind.map(|k| k.label_es()).unwrap_or("Unirse + Autosetter");
    eng.log(
        "COLECTIVOS",
        format!("✔ Lista de jefes [{lbl}] de '{from_name}' copiada a {count} cuentas del colectivo '{col_id}': {summary}"),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "actualizadas": count, "resumen_jefes": summary })),
    )
}

fn preset_payload_json(
    preset: &Option<BossSelectionPreset>,
    catalog: &[BossCatalogEntry],
    entities: &[MapEntityCatalogEntry],
) -> Value {
    match preset {
        Some(p) => {
            let (u_jefes, u_niveles) = collectives::count_boss_selection_stats(&p.unirse, catalog);
            let (m_jefes, m_niveles) = collectives::count_boss_selection_stats(&p.matar, catalog);
            let u_entidades = collectives::count_entity_selection_stats(&p.unirse, entities);
            let m_entidades = collectives::count_entity_selection_stats(&p.matar, entities);
            let res_u = collectives::summarize_boss_selection_es(&p.unirse, catalog);
            let res_m = collectives::summarize_boss_selection_es(&p.matar, catalog);
            let tropas_matar_n = p
                .boss_hunt
                .as_ref()
                .map(|b| b.tropas_matar.values().filter(|r| r.has_troops()).count())
                .unwrap_or(0);
            let mercado_marcados_n = p
                .mercado
                .as_ref()
                .map(|m| m.articulos_marcados().len())
                .unwrap_or(0);
            json!({
                "configurada": true,
                "perfil_completo": p.perfil_completo,
                "origen_cuenta": p.origen_cuenta,
                "actualizada_en": p.actualizada_en,
                "resumen_unirse": res_u,
                "resumen_matar": res_m,
                "unirse_jefes": u_jefes,
                "unirse_niveles": u_niveles,
                "unirse_entidades": u_entidades,
                "matar_jefes": m_jefes,
                "matar_niveles": m_niveles,
                "matar_entidades": m_entidades,
                "tropas_matar_reglas": tropas_matar_n,
                "mercado_articulos_marcados": mercado_marcados_n,
                "incluye_tropas_marchas": p.rally.is_some(),
                "incluye_matar_rallies": p.capabilities.is_some() || p.boss_hunt.is_some(),
                "incluye_mercado": p.mercado.is_some(),
                "incluye_farmeo": p.recolectar.is_some(),
            })
        }
        None => json!({
            "configurada": false,
            "perfil_completo": false,
            "origen_cuenta": "",
            "actualizada_en": "",
            "resumen_unirse": "Sin guardar",
            "resumen_matar": "Sin guardar",
            "unirse_jefes": 0,
            "unirse_niveles": 0,
            "unirse_entidades": 0,
            "matar_jefes": 0,
            "matar_niveles": 0,
            "matar_entidades": 0,
            "tropas_matar_reglas": 0,
            "mercado_articulos_marcados": 0,
            "incluye_tropas_marchas": false,
            "incluye_matar_rallies": false,
            "incluye_mercado": false,
            "incluye_farmeo": false,
        }),
    }
}

async fn api_jefes_preestablecida_get(State(eng): State<BotEngine>) -> Json<Value> {
    let st = eng.state.read().await;
    let info = preset_payload_json(
        &st.seleccion_jefes_preestablecida,
        &st.config.catalogo_jefes,
        &st.config.catalogo_entidades,
    );
    Json(json!({
        "ok": true,
        "info": info,
        "preestablecida": st.seleccion_jefes_preestablecida,
    }))
}

async fn api_jefes_preestablecida_guardar(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> (StatusCode, Json<Value>) {
    let (acc_name, info) = {
        let mut st = eng.state.write().await;
        let catalog = st.config.catalogo_jefes.clone();
        let ent_catalog = st.config.catalogo_entidades.clone();
        let Some(src_mut) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia origen no encontrada" })),
            );
        };
        src_mut.migrate_boss_lists();
        src_mut.migrate_variant_bosses();
        src_mut.touch_profile_saved_at();
        let src = src_mut.clone();
        let mut unirse = src.seleccion_jefes_unirse.clone();
        let mut matar = src.seleccion_jefes_setter.clone();
        sanitize_boss_selection(&mut unirse, &catalog);
        sanitize_boss_selection(&mut matar, &catalog);
        let preset = BossSelectionPreset::capture_from_account(&src, unirse, matar);
        st.seleccion_jefes_preestablecida = Some(preset);
        let info = preset_payload_json(&st.seleccion_jefes_preestablecida, &catalog, &ent_catalog);
        (src.nombre, info)
    };
    if let Err(e) = eng.persist_store().await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("No se pudo guardar la preestablecida en disco: {e}") })),
        );
    }
    eng.log(
        &acc_name,
        format!(
            "✔ Perfil preestablecido guardado (Unirse: {} jefes / {} niveles · Matar en rallies: {} jefes / {} niveles · Reglas tropas: {})",
            info["unirse_jefes"],
            info["unirse_niveles"],
            info["matar_jefes"],
            info["matar_niveles"],
            info["tropas_matar_reglas"],
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "seleccion_jefes_preestablecida": info,
        })),
    )
}

#[derive(Deserialize, Default)]
struct ApplyBossPresetReq {
    /// True = aplica a todas las instancias; False = solo a los IDs indicados en `instancias`.
    #[serde(default)]
    todas: bool,
    /// IDs de instancias destino cuando `todas` es false.
    #[serde(default)]
    instancias: Vec<String>,
    /// Lista a aplicar: "ambas" (defecto), "unirse" o "matar".
    #[serde(default)]
    lista: Option<String>,
    /// Alcance opcional: "solo_jefes" o "perfil_completo".
    #[serde(default)]
    alcance: Option<String>,
    /// Banderas opcionales para elegir qué bloques extra del perfil copiar.
    #[serde(default)]
    incluir_tropas_marchas: Option<bool>,
    #[serde(default)]
    incluir_matar_rallies: Option<bool>,
    #[serde(default)]
    incluir_mercado: Option<bool>,
    #[serde(default)]
    incluir_farmeo: Option<bool>,
}

async fn apply_preset_internal(
    eng: BotEngine,
    req: ApplyBossPresetReq,
    default_full_profile: bool,
) -> (StatusCode, Json<Value>) {
    if !req.todas && req.instancias.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Elige al menos una instancia o selecciona todas las instancias" })),
        );
    }
    let list_raw = req.lista.as_deref().unwrap_or("ambas").trim();
    let target_kind = if list_raw.is_empty() || list_raw.eq_ignore_ascii_case("ambas") {
        None
    } else {
        match BossListKind::from_str_opt(list_raw) {
            Some(k) => Some(k),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": "Lista no válida (usa ambas, unirse o matar)" })),
                );
            }
        }
    };
    let full_mode = match req.alcance.as_deref().map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("perfil_completo") || s.eq_ignore_ascii_case("completo") => true,
        Some(s) if s.eq_ignore_ascii_case("solo_jefes") => false,
        _ => default_full_profile,
    };
    let scope = PresetApplyScope {
        unirse: matches!(target_kind, None | Some(BossListKind::Unirse)),
        matar: matches!(target_kind, None | Some(BossListKind::Autosetter)),
        tropas_marchas: req.incluir_tropas_marchas.unwrap_or(full_mode),
        matar_rallies: req.incluir_matar_rallies.unwrap_or(full_mode),
        mercado: req.incluir_mercado.unwrap_or(full_mode),
        farmeo: req.incluir_farmeo.unwrap_or(full_mode),
    };

    let (applied_names, copied_sections, info, origen) = {
        let mut st = eng.state.write().await;
        let catalog = st.config.catalogo_jefes.clone();
        let ent_catalog = st.config.catalogo_entidades.clone();
        let Some(preset) = st.seleccion_jefes_preestablecida.clone() else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "No hay ningún perfil preestablecido guardado todavía" })),
            );
        };
        let mut selected: Vec<(u16, String)> = Vec::new();
        let mut sections_seen: Vec<&'static str> = Vec::new();
        for acc in st.accounts.values_mut() {
            let matches = req.todas || req.instancias.iter().any(|want| want == &acc.id);
            if !matches {
                continue;
            }
            // Solo actualiza los bloques elegidos del perfil; NUNCA toca colectivos, claves, identidad ni burbuja.
            let copied = preset.apply_to_account(acc, scope);
            for c in copied {
                if !sections_seen.contains(&c) {
                    sections_seen.push(c);
                }
            }
            selected.push((acc.puerto, acc.nombre.clone()));
        }
        selected.sort_by_key(|(p, _)| *p);
        let names: Vec<String> = selected.into_iter().map(|(_, n)| n).collect();
        let info = preset_payload_json(&st.seleccion_jefes_preestablecida, &catalog, &ent_catalog);
        (names, sections_seen, info, preset.origen_cuenta)
    };

    if applied_names.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Ninguna instancia coincidente encontrada" })),
        );
    }

    if let Err(e) = eng.persist_store().await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("No se pudo guardar en disco: {e}") })),
        );
    }

    let secciones_txt = copied_sections.join(", ");
    eng.log(
        "SISTEMA",
        format!(
            "✔ Perfil preestablecido (origen: {origen}) aplicado [{secciones_txt}] a {} instancia(s): {} (colectivos, claves, identidad y burbuja intactos)",
            applied_names.len(),
            applied_names.join(", ")
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "aplicadas": applied_names.len(),
            "instancias": applied_names,
            "bloques_copiados": copied_sections,
            "alcance": if full_mode { "perfil_completo" } else { "solo_jefes" },
            "lista": if target_kind.is_none() { "ambas" } else { list_raw },
            "seleccion_jefes_preestablecida": info,
        })),
    )
}

async fn api_jefes_preestablecida_aplicar(
    State(eng): State<BotEngine>,
    Json(req): Json<ApplyBossPresetReq>,
) -> (StatusCode, Json<Value>) {
    apply_preset_internal(eng, req, false).await
}

async fn api_perfil_preestablecido_aplicar(
    State(eng): State<BotEngine>,
    Json(req): Json<ApplyBossPresetReq>,
) -> (StatusCode, Json<Value>) {
    apply_preset_internal(eng, req, true).await
}

async fn api_instancia_perfil_guardar(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> (StatusCode, Json<Value>) {
    let (acc_name, fecha) = {
        let mut st = eng.state.write().await;
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia no encontrada" })),
            );
        };
        acc.migrate_boss_lists();
        acc.tareas.rally.sanitize();
        acc.tareas.boss_hunt.sanitize();
        acc.tareas.recolectar.sanitize();
        acc.tareas.mercado.sanitize();
        if !acc.tareas.mercado.compras_activas {
            acc.tareas.mercado.activa = false;
        }
        acc.touch_profile_saved_at();
        (acc.nombre.clone(), acc.perfil_actualizado_en.clone())
    };
    if let Err(e) = eng.persist_store().await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("No se pudo guardar el perfil: {e}") })),
        );
    }
    eng.log(&acc_name, format!("✔ Perfil propio guardado ({fecha})")).await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "perfil_actualizado_en": fecha })),
    )
}

async fn api_instancia_mercado_negro(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(mut req): Json<MarketTask>,
) -> (StatusCode, Json<Value>) {
    req.sanitize();
    // Seguridad: si el interruptor explícito de compras está desactivado, nunca activa la tarea.
    if !req.compras_activas {
        req.activa = false;
    } else {
        req.activa = true;
    }
    let (acc_name, marcados, fecha) = {
        let mut st = eng.state.write().await;
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia no encontrada" })),
            );
        };
        acc.tareas.mercado = req.clone();
        acc.touch_profile_saved_at();
        (
            acc.nombre.clone(),
            acc.tareas.mercado.articulos_marcados(),
            acc.perfil_actualizado_en.clone(),
        )
    };
    if let Err(e) = eng.persist_store().await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("No se pudo guardar el Mercado negro: {e}") })),
        );
    }
    let estado_txt = if req.compras_activas {
        "ACTIVADO por el usuario"
    } else {
        "SIN ACTIVAR (desactivado)"
    };
    eng.log(
        &acc_name,
        format!(
            "✔ Mercado negro guardado ({estado_txt} · {} artículo(s) marcados · solo recursos={})",
            marcados.len(),
            req.solo_con_recursos
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "mercado": req,
            "articulos_marcados": marcados,
            "perfil_actualizado_en": fecha,
        })),
    )
}

#[derive(Deserialize)]
struct SaveKillTroopRuleReq {
    /// Clave del jefe (ej. "ymir", "cerberus") o grupo (ej. "grupo:evento_rotativo", "grupo:todos").
    clave: String,
    /// None = elimina la regla personalizada para esta clave.
    regla: Option<KillRallyTroopRule>,
}

async fn api_instancia_tropas_matar(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(req): Json<SaveKillTroopRuleReq>,
) -> (StatusCode, Json<Value>) {
    let key = req.clave.trim().to_ascii_lowercase();
    if key.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Indica un jefe o grupo de jefes" })),
        );
    }
    let valid_group = matches!(
        key.as_str(),
        "grupo:todos"
            | "grupo:evento_rotativo"
            | "grupo:quincenal"
            | "grupo:fin_semana"
            | "grupo:temporada_especial"
            | "grupo:vikingo"
            | "grupo:normal_mapa"
    );
    let (acc_name, desc, pwr_m, fecha, tropas_matar) = {
        let mut st = eng.state.write().await;
        let valid_boss = st.config.catalogo_jefes.iter().any(|e| e.id.eq_ignore_ascii_case(&key));
        if !valid_group && !valid_boss {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": format!("Jefe o grupo no reconocido: '{key}'") })),
            );
        }
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia no encontrada" })),
            );
        };
        let (desc, pwr_m) = match req.regla {
            Some(mut rule) => {
                rule.sanitize();
                if rule.total_tropas() == 0 {
                    acc.tareas.boss_hunt.tropas_matar.remove(&key);
                    ("Regla eliminada (sin tropas)".to_string(), 0.0)
                } else {
                    let d = rule.describe_es();
                    let p = rule.effective_power_m();
                    acc.tareas.boss_hunt.tropas_matar.insert(key.clone(), rule);
                    (d, p)
                }
            }
            None => {
                acc.tareas.boss_hunt.tropas_matar.remove(&key);
                ("Regla eliminada".to_string(), 0.0)
            }
        };
        acc.touch_profile_saved_at();
        (
            acc.nombre.clone(),
            desc,
            pwr_m,
            acc.perfil_actualizado_en.clone(),
            acc.tareas.boss_hunt.tropas_matar.clone(),
        )
    };
    if let Err(e) = eng.persist_store().await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("No se pudo guardar las tropas para matar en rallies: {e}") })),
        );
    }
    eng.log(
        &acc_name,
        format!("✔ Tropas para matar en rallies [{key}]: {desc}"),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "clave": key,
            "descripcion": desc,
            "poder_estimado_m": pwr_m,
            "tropas_matar": tropas_matar,
            "perfil_actualizado_en": fecha,
        })),
    )
}

/// Safe dry-run simulation of collective membership, per-instance boss selection,
/// manual/descending priority, adaptive power model, Option A (T1 + Nathan Green) vs Option B (own troops),
/// and per-instance accepted/rejected bosses with literal reasons.
/// NEVER sends real marches or spends gems.
async fn api_colectivos_simular(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
) -> (StatusCode, Json<Value>) {
    let st = eng.state.read().await;
    let Some(col) = st.collectives.get(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "Colectivo no encontrado" })));
    };
    let catalog = &st.config.catalogo_jefes;
    let sample_norm_tier = col.setter.nivel_max.min(14).max(col.setter.nivel_min);
    let sample_high_tier = col.high_tier.nivel_min;
    let mut scouts = Vec::new();
    let mut setters = Vec::new();
    let mut setters_t1 = Vec::new();
    let mut setters_tropas = Vec::new();
    let mut joiners = Vec::new();
    let mut valid_accounts: Vec<&AccountConfig> = Vec::new();
    let mut rejected = Vec::new();
    let mut detalle_instancias = Vec::new();

    let mut members: Vec<&AccountConfig> = st
        .accounts
        .values()
        .filter(|a| a.collective_id.as_deref() == Some(id.as_str()))
        .collect();
    members.sort_by_key(|a| a.puerto);

    for acc in members {
        match collectives::validate_membership(acc, &st.collectives) {
            Ok(_) => {
                valid_accounts.push(acc);
                if acc.capabilities.can_scout() {
                    scouts.push(acc.nombre.clone());
                }
                if acc.capabilities.can_start_t1() {
                    setters_t1.push(acc.nombre.clone());
                }
                if acc.capabilities.can_start_troops() {
                    setters_tropas.push(acc.nombre.clone());
                }
                if acc.capabilities.can_start_any() {
                    setters.push(acc.nombre.clone());
                }
                if acc.capabilities.can_join() {
                    joiners.push(acc.nombre.clone());
                }
            }
            Err(e) => rejected.push(json!({ "cuenta": acc.nombre, "error": e.to_string() })),
        }
    }

    // Build evaluation queue: live pending queue OR realistic Evony sample covering Semanales, Quincenales & Vikingos
    let now = Local::now().timestamp();
    let real_pending: Vec<collectives::QueuedBoss> = st
        .queues
        .list_prioritized(col)
        .into_iter()
        .filter(|b| b.status == collectives::BossStatus::Pending)
        .collect();
    let usando_muestra = real_pending.is_empty();
    let mut eval_queue: Vec<collectives::QueuedBoss> = if !usando_muestra {
        real_pending
    } else {
        let any_personal = valid_accounts.iter().any(|a| {
            a.boss_selection_for(BossListKind::Unirse).personalizada
                || a.boss_selection_for(BossListKind::Autosetter).personalizada
        });
        let mut sample_specs: Vec<(&str, u8, Option<&str>)> = if any_personal {
            vec![
                ("lava_turtle", 5, None),
                ("lava_turtle", 6, None),
                ("lava_turtle", 7, None),
                ("cerberus", 5, None),
                ("hydra", 1, None),
                ("hydra", 3, None),
                ("hydra", 5, None),
                ("bayard", 5, None),
                ("ymir", 7, None),
                ("pan_ranged", 6, None),
                ("pan_ground", 6, None),
                ("sphinx", 8, None),
                ("santa", 5, None),
                ("viking", 25, Some("facil")),
                ("viking", 45, Some("dificil")),
                ("kamaitachi", 12, None),
                ("phoenix", 15, None),
                ("minotaur", 9, None),
                ("garmr", 23, None),
            ]
        } else {
            let mut specs: Vec<(&str, u8, Option<&str>)> = vec![
                ("lava_turtle", 7, None),
                ("cerberus", 5, None),
                ("hydra", 5, None),
                ("ymir", 7, None),
                ("pan_ranged", 6, None),
                ("sphinx", 8, None),
                ("viking", 25, Some("facil")),
                ("viking", 45, Some("dificil")),
            ];
            if col.high_tier.activo && !setters_t1.is_empty() {
                specs.insert(0, ("ymir", sample_high_tier, None));
            }
            specs
        };
        // Keep unique (boss, tier, diff)
        sample_specs.dedup();
        let mut sample: Vec<collectives::QueuedBoss> = sample_specs
            .into_iter()
            .enumerate()
            .map(|(i, (bt, lv, diff))| collectives::QueuedBoss {
                id: format!("sim_{i}"),
                collective_id: col.id.clone(),
                server_id: col.server_id.clone(),
                boss_type: bt.to_string(),
                tier: lv,
                difficulty: diff.map(String::from),
                x: col.filtros.hive_x.unwrap_or(500) + (i as i32 * 5),
                y: col.filtros.hive_y.unwrap_or(500) + (i as i32 * 3),
                detected_at: now - (90 - i as i64 * 5),
                expires_at: now + 300,
                source: BossSource::VisualScout,
                reported_by: "Simulación".into(),
                status: collectives::BossStatus::Pending,
                claimed_by: None,
                rally_mode: collectives::select_rally_plan(col, lv).mode,
                notes: "muestra dry-run".into(),
            })
            .collect();
        sample.sort_by_key(|b| collectives::boss_priority_key(col, b));
        sample
    };
    eval_queue.sort_by_key(|b| collectives::boss_priority_key(col, b));

    let format_boss_label = |bt: &str, tier: u8, diff: Option<&str>| -> String {
        let cat_entry = catalog.iter().find(|c| c.id.eq_ignore_ascii_case(bt));
        let name = cat_entry.map(|c| c.nombre_es.as_str()).unwrap_or(bt);
        match diff {
            Some(d) => format!("{name} ({d}) Nv.{tier}"),
            None => {
                let tv = collectives::format_boss_tier_or_variant(cat_entry, tier);
                format!("{name} {tv}")
            }
        }
    };

    // Per-instance simulation: which bosses each account ACCEPTS vs REJECTS and exact literal reason
    for acc in &valid_accounts {
        let describe_plan = |tier: u8| -> String {
            if acc.capabilities.desactivada {
                return "Desactivada".into();
            }
            let assess = collectives::evaluate_boss_power(col, acc, &valid_accounts, "ymir", tier);
            match assess.verdict {
                PowerVerdict::SafeToKill => {
                    if let Some(p) = assess.plan {
                        match p.mode {
                            collectives::RallyDispatchMode::HighTierAlliance1Troop => format!(
                                "✅ Iniciar T1 ({} · general={} · {}m · poder {:.1}M/{:.1}M)",
                                p.tropa_desc,
                                p.general_t1.as_deref().unwrap_or("Nathan Green"),
                                p.rally_minutos,
                                assess.available_power_m,
                                assess.required_power_m
                            ),
                            collectives::RallyDispatchMode::NormalTroops => format!(
                                "✅ Iniciar tropas ({} · {}m · poder {:.1}M/{:.1}M)",
                                p.tropa_desc, p.rally_minutos, assess.available_power_m, assess.required_power_m
                            ),
                        }
                    } else {
                        "Omitir".into()
                    }
                }
                PowerVerdict::UncertainAlliancePower => {
                    format!("⚠ INCIERTO (T1 + {}): {}", acc.capabilities.general_t1, assess.motivo)
                }
                PowerVerdict::InsufficientPower => format!("❌ Saltar (sin poder): {}", assess.motivo),
                PowerVerdict::BossNotAllowedForInstance => format!("🚫 Rechazado: {}", assess.motivo),
                PowerVerdict::ModeNotEnabled => {
                    if acc.capabilities.can_join() {
                        format!("⚡ Unirse rápido (preset {} · {:.1}M)", acc.tareas.rally.preset, acc.capabilities.poder_marcha_m)
                    } else if acc.capabilities.can_scout() {
                        "🔭 Solo buscar y encolar".into()
                    } else {
                        "Omitir".into()
                    }
                }
            }
        };

        let mut unirse_aceptados = Vec::new();
        let mut unirse_rechazados = Vec::new();
        let mut setter_aceptados = Vec::new();
        let mut setter_rechazados = Vec::new();

        for boss in &eval_queue {
            let lbl = format_boss_label(&boss.boss_type, boss.tier, boss.difficulty.as_deref());
            if acc.capabilities.desactivada {
                unirse_rechazados.push(json!({ "jefe": lbl, "motivo": "Instancia desactivada" }));
                setter_rechazados.push(json!({ "jefe": lbl, "motivo": "Instancia desactivada" }));
                continue;
            }

            // LISTA A: Unirse a rallies (joiner)
            if !acc.capabilities.can_join() {
                unirse_rechazados.push(json!({ "jefe": lbl, "motivo": "Unirse rápido desmarcado en esta instancia" }));
            } else {
                match collectives::check_instance_boss_allowed_for_list(
                    acc,
                    col,
                    catalog,
                    BossListKind::Unirse,
                    &boss.boss_type,
                    boss.tier,
                    boss.difficulty.as_deref(),
                ) {
                    Ok(()) => {
                        unirse_aceptados.push(json!({
                            "jefe": lbl,
                            "accion": format!(
                                "Unirse rápido (Preset {} · {} + {})",
                                acc.tareas.rally.preset,
                                acc.tareas.rally.general_principal_union,
                                acc.tareas.rally.general_asistente_union
                            ),
                            "motivo": "Permitido en [Lista Unirse]",
                        }));
                    }
                    Err(reason) => {
                        unirse_rechazados.push(json!({ "jefe": lbl, "motivo": reason }));
                    }
                }
            }

            // LISTA B: Autosetter (buscar + iniciar rally T1/tropas + poder adaptativo)
            if !acc.capabilities.can_scout() && !acc.capabilities.can_start_any() {
                setter_rechazados.push(json!({ "jefe": lbl, "motivo": "Buscar e Iniciar rally desmarcados en esta instancia" }));
            } else {
                match collectives::check_instance_boss_allowed_for_list(
                    acc,
                    col,
                    catalog,
                    BossListKind::Autosetter,
                    &boss.boss_type,
                    boss.tier,
                    boss.difficulty.as_deref(),
                ) {
                    Err(reason) => {
                        setter_rechazados.push(json!({ "jefe": lbl, "motivo": reason }));
                    }
                    Ok(()) => {
                        if acc.capabilities.can_start_any() {
                            let assess = collectives::evaluate_boss_power_for_instance(
                                col,
                                acc,
                                &valid_accounts,
                                catalog,
                                &boss.boss_type,
                                boss.tier,
                                boss.difficulty.as_deref(),
                            );
                            match assess.verdict {
                                PowerVerdict::SafeToKill => {
                                    let p = assess.plan.as_ref().unwrap();
                                    let accion = match p.mode {
                                        collectives::RallyDispatchMode::HighTierAlliance1Troop => format!(
                                            "Iniciar T1 + {}",
                                            p.general_t1.as_deref().unwrap_or("Nathan Green")
                                        ),
                                        collectives::RallyDispatchMode::NormalTroops => {
                                            format!("Iniciar con tropas ({})", p.tropa_desc)
                                        }
                                    };
                                    setter_aceptados.push(json!({
                                        "jefe": lbl,
                                        "accion": accion,
                                        "motivo": assess.motivo,
                                    }));
                                }
                                PowerVerdict::UncertainAlliancePower
                                | PowerVerdict::InsufficientPower
                                | PowerVerdict::BossNotAllowedForInstance => {
                                    setter_rechazados.push(json!({ "jefe": lbl, "motivo": assess.motivo }));
                                }
                                PowerVerdict::ModeNotEnabled => {
                                    if acc.capabilities.can_scout() {
                                        setter_aceptados.push(json!({
                                            "jefe": lbl,
                                            "accion": "Buscar y encolar",
                                            "motivo": "Permitido en [Lista Autosetter] (buscadora)",
                                        }));
                                    } else {
                                        setter_rechazados.push(json!({ "jefe": lbl, "motivo": assess.motivo }));
                                    }
                                }
                            }
                        } else {
                            setter_aceptados.push(json!({
                                "jefe": lbl,
                                "accion": "Buscar y encolar",
                                "motivo": "Permitido en [Lista Autosetter]",
                            }));
                        }
                    }
                }
            }
        }

        // Combined legacy view prefers setter list when setter/scout active, else joiner list
        let (jefes_aceptados, jefes_rechazados) = if acc.capabilities.can_start_any() || acc.capabilities.can_scout() {
            (setter_aceptados.clone(), setter_rechazados.clone())
        } else {
            (unirse_aceptados.clone(), unirse_rechazados.clone())
        };

        let (_, _, sim_si_falta_asistente) = murderbot_core::rally_manual::simulate_join_generals_plan(
            &acc.tareas.rally,
            &[acc.tareas.rally.general_principal_union.as_str()],
            &["Favorito libre"],
        );
        let (_, _, sim_si_falta_principal) = murderbot_core::rally_manual::simulate_join_generals_plan(
            &acc.tareas.rally,
            &[acc.tareas.rally.general_asistente_union.as_str()],
            &["Favorito libre"],
        );
        let ent_cat = &st.config.catalogo_entidades;
        let list_entities = |kind: BossListKind| -> Vec<String> {
            let sel = acc.boss_selection_for(kind);
            ent_cat
                .iter()
                .filter(|e| sel.entidades.get(&e.id).copied().unwrap_or(false))
                .map(|e| e.nombre_es.clone())
                .collect()
        };
        detalle_instancias.push(json!({
            "id": acc.id,
            "cuenta": acc.nombre,
            "funciones": acc.capabilities.describe_es(),
            "poder_marcha_m": acc.capabilities.poder_marcha_m,
            "personalizada": acc.boss_selection_for(BossListKind::Unirse).personalizada || acc.boss_selection_for(BossListKind::Autosetter).personalizada,
            "resumen_jefes": collectives::summarize_instance_boss_selection_es(acc, catalog),
            "resumen_jefes_unirse": collectives::summarize_instance_boss_list_es(acc, catalog, BossListKind::Unirse),
            "resumen_jefes_setter": collectives::summarize_instance_boss_list_es(acc, catalog, BossListKind::Autosetter),
            "entidades_unirse": list_entities(BossListKind::Unirse),
            "entidades_setter": list_entities(BossListKind::Autosetter),
            "general_principal_union": acc.tareas.rally.general_principal_union,
            "general_asistente_union": acc.tareas.rally.general_asistente_union,
            "fallback_sin_general": acc.tareas.rally.fallback_sin_general,
            "generales_union_resumen": acc.tareas.rally.describe_join_generals_es(),
            "sim_falta_asistente": sim_si_falta_asistente,
            "sim_falta_principal": sim_si_falta_principal,
            "si_jefe_normal": format!("Lv{sample_norm_tier} → {}", describe_plan(sample_norm_tier)),
            "si_jefe_rango_superior": format!("Lv{sample_high_tier} → {}", describe_plan(sample_high_tier)),
            "avisos_vikingos": murderbot_core::vikings::Destinations::for_account(acc).label(),
            "formaciones": acc.tareas.boss_hunt.formaciones,
            "tropas_matar": acc.tareas.boss_hunt.tropas_matar,
            "unirse_aceptados": unirse_aceptados,
            "unirse_rechazados": unirse_rechazados,
            "setter_aceptados": setter_aceptados,
            "setter_rechazados": setter_rechazados,
            "jefes_aceptados": jefes_aceptados,
            "jefes_rechazados": jefes_rechazados,
        }));
    }

    let mut cola_evaluada = Vec::new();
    let mut jefes_descartados_poder = Vec::new();
    let mut jefe_elegido: Option<Value> = None;

    for (pos, boss) in eval_queue.iter().enumerate() {
        let lbl = format_boss_label(&boss.boss_type, boss.tier, boss.difficulty.as_deref());
        // Pick best setter among valid accounts respecting per-instance selection AND adaptive power
        let mut best_safe: Option<(&AccountConfig, collectives::PowerAssessment)> = None;
        let mut best_uncertain: Option<(&AccountConfig, collectives::PowerAssessment)> = None;
        let mut best_insuff: Option<(&AccountConfig, collectives::PowerAssessment)> = None;
        let mut blocked_reasons: Vec<String> = Vec::new();

        for acc in &valid_accounts {
            if !acc.capabilities.can_start_any() {
                continue;
            }
            let a = collectives::evaluate_boss_power_for_instance(
                col,
                acc,
                &valid_accounts,
                catalog,
                &boss.boss_type,
                boss.tier,
                boss.difficulty.as_deref(),
            );
            match a.verdict {
                PowerVerdict::SafeToKill => {
                    if best_safe.is_none() {
                        best_safe = Some((acc, a));
                    }
                }
                PowerVerdict::UncertainAlliancePower => {
                    if best_uncertain.is_none() {
                        best_uncertain = Some((acc, a));
                    }
                }
                PowerVerdict::InsufficientPower => {
                    if best_insuff.is_none() {
                        best_insuff = Some((acc, a));
                    }
                }
                PowerVerdict::BossNotAllowedForInstance => {
                    blocked_reasons.push(a.motivo);
                }
                PowerVerdict::ModeNotEnabled => {}
            }
        }
        let boss_pwr = collectives::estimated_boss_power_with_diff_m(
            col,
            &boss.boss_type,
            boss.tier,
            boss.difficulty.as_deref(),
        );
        let req_pwr = ((boss_pwr * (1.0 + col.margen_seguridad_pct.max(0.0) / 100.0)) * 10.0).round() / 10.0;

        let entry = if let Some((setter_acc, assess)) = best_safe {
            let plan = assess.plan.as_ref().unwrap();
            let joiner_troops: Vec<String> = valid_accounts
                .iter()
                .filter(|j| {
                    j.id != setter_acc.id
                        && j.capabilities.can_join()
                        && collectives::check_instance_boss_allowed_for_list(
                            j,
                            col,
                            catalog,
                            BossListKind::Unirse,
                            &boss.boss_type,
                            boss.tier,
                            boss.difficulty.as_deref(),
                        )
                        .is_ok()
                })
                .map(|j| {
                    let gp = j.tareas.rally.general_principal_union.trim();
                    let ga = j.tareas.rally.general_asistente_union.trim();
                    let g_tag = match (gp.is_empty(), ga.is_empty()) {
                        (false, false) => format!(" · {gp} + {ga}"),
                        (false, true) => format!(" · {gp}"),
                        _ => String::new(),
                    };
                    if plan.allow_farm_joiners_one_troop {
                        format!("{}: 1 T1{g_tag} (Preset {} · {:.1}M)", j.nombre, j.tareas.rally.preset, j.capabilities.poder_marcha_m)
                    } else {
                        format!("{}: Preset {}{g_tag} ({:.1}M)", j.nombre, j.tareas.rally.preset, j.capabilities.poder_marcha_m)
                    }
                })
                .collect();
            let v = json!({
                "orden": pos + 1,
                "jefe": lbl,
                "coords": format!("({},{})", boss.x, boss.y),
                "estado": "ELEGIDO",
                "ejecutora": setter_acc.nombre,
                "modo": plan.mode,
                "general": plan.general_t1.as_deref().unwrap_or("Preset"),
                "tropas_ejecutora": plan.tropa_desc,
                "tropas_granjas": joiner_troops,
                "poder_jefe_m": assess.boss_power_m,
                "poder_requerido_m": assess.required_power_m,
                "poder_disponible_m": assess.available_power_m,
                "motivo": assess.motivo,
            });
            if jefe_elegido.is_none() {
                jefe_elegido = Some(v.clone());
            }
            v
        } else if let Some((setter_acc, assess)) = best_uncertain {
            let v = json!({
                "orden": pos + 1,
                "jefe": lbl,
                "coords": format!("({},{})", boss.x, boss.y),
                "estado": "INCIERTO_ALIANZA",
                "ejecutora": setter_acc.nombre,
                "poder_jefe_m": assess.boss_power_m,
                "poder_requerido_m": assess.required_power_m,
                "poder_disponible_m": assess.available_power_m,
                "motivo": assess.motivo,
            });
            jefes_descartados_poder.push(v.clone());
            v
        } else if let Some((setter_acc, assess)) = best_insuff {
            let v = json!({
                "orden": pos + 1,
                "jefe": lbl,
                "coords": format!("({},{})", boss.x, boss.y),
                "estado": "DESCARTADO_SIN_PODER",
                "ejecutora": setter_acc.nombre,
                "poder_jefe_m": assess.boss_power_m,
                "poder_requerido_m": assess.required_power_m,
                "poder_disponible_m": assess.available_power_m,
                "motivo": assess.motivo,
            });
            jefes_descartados_poder.push(v.clone());
            v
        } else if !blocked_reasons.is_empty() {
            json!({
                "orden": pos + 1,
                "jefe": lbl,
                "coords": format!("({},{})", boss.x, boss.y),
                "estado": "FILTRADO_INSTANCIA",
                "poder_jefe_m": boss_pwr,
                "poder_requerido_m": req_pwr,
                "poder_disponible_m": 0.0,
                "motivo": blocked_reasons.join(" | "),
            })
        } else {
            json!({
                "orden": pos + 1,
                "jefe": lbl,
                "coords": format!("({},{})", boss.x, boss.y),
                "estado": "SIN_EJECUTORA",
                "poder_jefe_m": boss_pwr,
                "poder_requerido_m": req_pwr,
                "poder_disponible_m": 0.0,
                "motivo": format!("Ninguna instancia del colectivo tiene activado iniciar rallies para {lbl}"),
            })
        };
        cola_evaluada.push(entry);
    }

    let mut sin_colectivo_accs: Vec<&AccountConfig> = st
        .accounts
        .values()
        .filter(|a| {
            a.collective_id
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        })
        .collect();
    sin_colectivo_accs.sort_by_key(|a| a.puerto);
    let sin_colectivo: Vec<Value> = sin_colectivo_accs
        .into_iter()
        .map(|a| {
            json!({
                "id": a.id,
                "cuenta": a.nombre,
                "estado": "Sin colectivo",
                "burbuja_activa": a.tareas.escudo.activa,
                "recoleccion_activa": a.tareas.recolectar.activa,
                "motivo": "Sin colectivo (en blanco): no entra en cola común ni busca/inicia/se une a jefes de colectivo; su burbuja y funciones independientes siguen según su configuración",
            })
        })
        .collect();

    let sample_normal = collectives::select_rally_plan(col, sample_norm_tier);
    let sample_high = collectives::select_rally_plan(col, sample_high_tier);
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "dry_run_only": true,
            "colectivo": col.id,
            "servidor": col.server_id,
            "key_stale": collectives::is_key_stale(col),
            "resumen_seleccion": collectives::summarize_selection_es(col),
            "criterio_orden": "1) Prioridad manual (subir/bajar) -> 2) Mayor a menor nivel -> 3) Más cercano a colmena -> 4) Más antiguo",
            "margen_seguridad_pct": col.margen_seguridad_pct,
            "usando_muestra": usando_muestra,
            "scouts": scouts,
            "setters": setters,
            "setters_t1": setters_t1,
            "setters_tropas": setters_tropas,
            "joiners": joiners,
            "rechazadas": rejected,
            "sin_colectivo": sin_colectivo,
            "detalle_instancias": detalle_instancias,
            "cola_evaluada": cola_evaluada,
            "jefe_elegido": jefe_elegido,
            "jefes_descartados_poder": jefes_descartados_poder,
            "cola_actual": st.queues.list(&id).len(),
            "plan_normal_ejemplo": sample_normal,
            "plan_rango_superior_ejemplo": sample_high,
        })),
    )
}

async fn api_recoleccion_save(
    State(eng): State<BotEngine>,
    AxPath(id): AxPath<String>,
    Json(mut g): Json<GatherTask>,
) -> (StatusCode, Json<Value>) {
    g.sanitize();
    let (acc_name, summary) = {
        let mut st = eng.state.write().await;
        let Some(acc) = st.accounts.get_mut(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia no encontrada" })),
            );
        };
        acc.tareas.recolectar = g.clone();
        acc.touch_profile_saved_at();
        let summary = acc.tareas.recolectar.summarize_es();
        (acc.nombre.clone(), summary)
    };
    eng.save_store().await;
    eng.log(
        &acc_name,
        format!(
            "✔ [RECOLECCIÓN] Guardada ({}) · {summary}",
            if g.activa { "ACTIVA" } else { "PAUSADA" }
        ),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "resumen_recoleccion": summary, "recolectar": g })),
    )
}

async fn api_recoleccion_copiar(
    State(eng): State<BotEngine>,
    AxPath((from_id, to_id)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    if from_id == to_id {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Origen y destino son la misma instancia" })),
        );
    }
    let (from_name, to_name, summary) = {
        let mut st = eng.state.write().await;
        let Some(src) = st.accounts.get(&from_id).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia origen no encontrada" })),
            );
        };
        let Some(dst) = st.accounts.get_mut(&to_id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia destino no encontrada" })),
            );
        };
        dst.tareas.recolectar = src.tareas.recolectar.clone();
        dst.tareas.recolectar.sanitize();
        let summary = dst.tareas.recolectar.summarize_es();
        (src.nombre, dst.nombre.clone(), summary)
    };
    eng.save_store().await;
    eng.log(
        &to_name,
        format!("✔ [RECOLECCIÓN] Configuración copiada desde '{from_name}': {summary}"),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "resumen_recoleccion": summary })),
    )
}

async fn api_recoleccion_copiar_colectivo(
    State(eng): State<BotEngine>,
    AxPath((from_id, col_id)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    let (from_name, updated, summary) = {
        let mut st = eng.state.write().await;
        if !st.collectives.contains_key(&col_id) {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Colectivo destino no encontrado" })),
            );
        }
        let Some(src) = st.accounts.get(&from_id).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": "Instancia origen no encontrada" })),
            );
        };
        let summary = src.tareas.recolectar.summarize_es();
        let mut cnt = 0usize;
        for acc in st.accounts.values_mut() {
            if acc.collective_id.as_deref() == Some(col_id.as_str()) && acc.id != from_id {
                acc.tareas.recolectar = src.tareas.recolectar.clone();
                acc.tareas.recolectar.sanitize();
                cnt += 1;
            }
        }
        (src.nombre, cnt, summary)
    };
    eng.save_store().await;
    eng.log(
        "COLECTIVOS",
        format!("✔ [RECOLECCIÓN] Configuración de '{from_name}' copiada a {updated} cuentas de '{col_id}': {summary}"),
    )
    .await;
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "actualizadas": updated, "resumen_recoleccion": summary })),
    )
}

#[derive(Deserialize, Default)]
struct GatherSimReq {
    #[serde(default)]
    id: Option<String>,
}

/// Safe dry-run simulation of resource gathering per instance (zero real marches, zero gems).
async fn api_recoleccion_simular(
    State(eng): State<BotEngine>,
    Json(req): Json<GatherSimReq>,
) -> Json<Value> {
    let st = eng.state.read().await;
    let now = Local::now().timestamp();
    let mut accs: Vec<&AccountConfig> = st
        .accounts
        .values()
        .filter(|a| req.id.as_deref().is_none_or(|want| want.is_empty() || a.id == want))
        .collect();
    accs.sort_by_key(|a| a.puerto);

    let reportes: Vec<_> = accs
        .into_iter()
        .map(|acc| {
            let rt = st.runtime.get(&acc.id);
            let rally_prio = acc
                .collective_id
                .as_deref()
                .is_some_and(|cid| st.queues.is_priority_active(cid, now));
            murderbot_core::tasks::evaluate_gather_simulation(acc, rt, &st.config, rally_prio)
        })
        .collect();

    Json(json!({
        "ok": true,
        "dry_run_only": true,
        "svs_activo": st.config.svs,
        "total_instancias": reportes.len(),
        "reportes": reportes,
    }))
}

async fn api_shot(State(eng): State<BotEngine>, AxPath(port): AxPath<u16>) -> impl IntoResponse {
    let st = eng.state.read().await;
    if let Some(bytes) = st.shots_jpeg.get(&port) {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes.clone(),
        )
            .into_response()
    } else {
        (StatusCode::NOT_FOUND, "no screenshot yet").into_response()
    }
}

#[derive(Deserialize)]
struct CropReq {
    puerto: u16,
    nombre: String,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

async fn api_recortar(State(eng): State<BotEngine>, Json(req): Json<CropReq>) -> Json<Value> {
    let raw = {
        let st = eng.state.read().await;
        st.raw_frames.get(&req.puerto).cloned()
    };
    let Some(frame) = raw else {
        return Json(json!({ "ok": false, "error": "Sin captura activa para ese puerto" }));
    };
    match frame.crop_png(req.x, req.y, req.w, req.h) {
        Ok(png) => {
            let safe: String = req
                .nombre
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            let path = eng.templates_dir.join(format!("{}.png", if safe.is_empty() { "tpl" } else { &safe }));
            if tokio::fs::write(&path, png).await.is_ok() {
                eng.log("PLANTILLAS", format!("✔ Guardada plantilla {:?}", path.file_name().unwrap())).await;
                return Json(json!({ "ok": true, "path": path.to_string_lossy() }));
            }
            Json(json!({ "ok": false, "error": "No se pudo escribir archivo" }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn http_req(addr: SocketAddr, raw: &str) -> (u16, String, String) {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(raw.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let text = String::from_utf8_lossy(&buf).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, head.to_string(), body.to_string())
    }

    #[tokio::test]
    async fn auth_mobile_and_emergency_endpoints_behave_safely() {
        let tmp = std::env::temp_dir().join(format!("arista_web_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let store = tmp.join("store.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));
        let eng = BotEngine::new_with_keys_path(store, keys_file, tmp.join("tpl"), ocr, None);
        {
            let mut st = eng.state.write().await;
            st.accounts.clear();
            st.runtime.clear();
            st.config.dry_run = true;
            st.accounts.insert(
                "test_acc".into(),
                AccountConfig {
                    id: "test_acc".into(),
                    nombre: "CUENTA_TEST".into(),
                    device: "127.0.0.1:5999".into(),
                    puerto: 5999,
                    rol: RoleProfile::Farm,
                    evony_pkg: "com.topgamesinc.evony".into(),
                    width: 540,
                    height: 960,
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
                },
            );
            let mut rt = murderbot_core::models::AccountRuntime::default();
            rt.shield_until = Some(Local::now().timestamp() + 7200);
            st.runtime.insert("test_acc".into(), rt);
        }
        eng.log("CUENTA_TEST", "⚠ Error de prueba controlado").await;

        let token = "test-secret-token-1234567890".to_string();
        let auth = PanelAuth::from_token(token.clone(), tmp.join("panel-token.txt"));
        let app = build_router(eng, auth);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        // 1. Unauthenticated requests must be rejected with 401
        let (st_root, _, body_root) = http_req(addr, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").await;
        assert_eq!(st_root, 401);
        assert!(body_root.contains("Acceso protegido"));

        let (st_m, _, _) = http_req(addr, "GET /m HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").await;
        assert_eq!(st_m, 401);

        let (st_api, _, _) = http_req(addr, "GET /api/estado HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").await;
        assert_eq!(st_api, 401);

        let (st_stop, _, _) = http_req(addr, "POST /api/todas/detener HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        assert_eq!(st_stop, 401);

        let (st_bub, _, _) = http_req(addr, "POST /api/emergencia/burbuja/test_acc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        assert_eq!(st_bub, 401);

        // 2. Wrong password rejected
        let bad_form = "token=clave-incorrecta&next=%2Fm";
        let (st_bad, _, _) = http_req(
            addr,
            &format!("POST /auth/login HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", bad_form.len(), bad_form),
        ).await;
        assert_eq!(st_bad, 401);

        // 3. Valid login sets HttpOnly cookie and redirects
        let ok_form = format!("token={token}&next=%2Fm");
        let (st_ok, hdr_ok, _) = http_req(
            addr,
            &format!("POST /auth/login HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", ok_form.len(), ok_form),
        ).await;
        assert_eq!(st_ok, 303);
        let cookie_line = hdr_ok
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
            .expect("Set-Cookie header");
        assert!(cookie_line.contains("HttpOnly"));
        let cookie_pair = cookie_line.split_once(':').unwrap().1.trim().split(';').next().unwrap();

        // 4. Cookie grants access to /m and mobile UA on /
        let (st_m_ok, _, body_m) = http_req(
            addr,
            &format!("GET /m HTTP/1.1\r\nHost: 127.0.0.1\r\nCookie: {cookie_pair}\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_m_ok, 200);
        assert!(body_m.contains("Control Móvil"));

        let (st_ua_m, _, body_ua_m) = http_req(
            addr,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUser-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)\r\nCookie: {cookie_pair}\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_ua_m, 200);
        assert!(body_ua_m.contains("Control Móvil"));

        // 5. Bearer token grants access to /api/estado with shield_until, shield_expires_at, and last_error
        let (st_est, _, body_est) = http_req(
            addr,
            &format!("GET /api/estado HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_est, 200);
        let parsed: Value = serde_json::from_str(&body_est).unwrap();
        assert!(parsed["last_error"]["msg"].as_str().unwrap_or("").contains("Error de prueba"));
        let test_inst = parsed["instancias"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["config"]["id"] == "test_acc")
            .unwrap();
        assert!(test_inst["runtime"]["shield_until"].as_i64().is_some());
        assert!(test_inst["runtime"]["shield_expires_at"].as_str().is_some());

        // 6. Safe error responses on emergency actions (no real game taps)
        let (st_404_b, _, _) = http_req(
            addr,
            &format!("POST /api/emergencia/burbuja/no_existe HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_404_b, 404);

        let (st_dry_b, _, body_dry_b) = http_req(
            addr,
            &format!("POST /api/emergencia/burbuja/test_acc HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_dry_b, 409);
        assert!(body_dry_b.contains("DRY-RUN"));

        let (st_404_r, _, _) = http_req(
            addr,
            &format!("POST /api/emergencia/reintentar/no_existe HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_404_r, 404);

        let (st_404_a, _, _) = http_req(
            addr,
            &format!("POST /api/accion/iniciar/no_existe HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_404_a, 404);

        let (st_400_t, _, _) = http_req(
            addr,
            &format!("POST /api/todas/invalida HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_400_t, 400);

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn collectives_roles_high_tier_and_server_isolation_end_to_end() {
        let tmp = std::env::temp_dir().join(format!("arista_col_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let store = tmp.join("store.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));
        let eng = BotEngine::new_with_keys_path(store, keys_file, tmp.join("tpl"), ocr, None);
        {
            let mut st = eng.state.write().await;
            st.accounts.clear();
            st.runtime.clear();
            st.config.dry_run = true;
            for (id, nombre, port) in [
                ("bs_5635", "TOM Jr", 5635u16),
                ("bs_5575", "SANMAN CHEFI", 5575),
                ("bs_5555", "TOMAS R3", 5555),
                ("bs_5900", "OTHER_SRV", 5900),
            ] {
                st.accounts.insert(
                    id.into(),
                    AccountConfig {
                        id: id.into(),
                        nombre: nombre.into(),
                        device: format!("127.0.0.1:{port}"),
                        puerto: port,
                        rol: RoleProfile::Farm,
                        evony_pkg: "com.topgamesinc.evony".into(),
                        width: 540,
                        height: 960,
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
                    },
                );
            }
        }

        let token = "col-test-token-9876543210".to_string();
        let auth = PanelAuth::from_token(token.clone(), tmp.join("panel-token.txt"));
        let app = build_router(eng, auth);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let post_json = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };

        // 1. Create two isolated server collectives simultaneously (srv1 with High-Tier 18-21 ON, srv2 separate)
        let c1 = r#"{"id":"srv1","nombre":"Colectivo S1001","server_id":"S1001","key":"clave-local-s1","activo":true,"high_tier":{"activo":true,"nivel_min":18,"nivel_max":21,"setter_una_tropa":true,"setter_preset_una_tropa":8,"rally_minutos":10,"permitir_granjas_una_tropa":true}}"#;
        let (st1, _, _) = http_req(addr, &post_json("/api/colectivos", c1)).await;
        assert_eq!(st1, 200);

        let c2 = r#"{"id":"srv2","nombre":"Colectivo S2002","server_id":"S2002","key":"clave-local-s2","activo":true}"#;
        let (st2, _, _) = http_req(addr, &post_json("/api/colectivos", c2)).await;
        assert_eq!(st2, 200);

        // 2. Assign combinable capabilities:
        //    TOM Jr = Opción A (Buscar + Iniciar T1 con Nathan Green + Unirse rápido)
        //    SANMAN CHEFI = Opción B (Buscar + Iniciar con tropas + Unirse rápido)
        //    TOMAS R3 = Joiner only, OTHER_SRV = wrong server
        let (sr1, _, b1) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5635", r#"{"buscar_jefes":true,"iniciar_rally_t1":true,"iniciar_rally_tropas":false,"unirse_rapido":true,"desactivada":false,"general_t1":"Nathan Green","preset_t1":8,"collective_id":"srv1","collective_key":"clave-local-s1","server_id":"S1001"}"#),
        ).await;
        assert_eq!(sr1, 200);
        assert!(serde_json::from_str::<Value>(&b1).unwrap()["validacion_error"].is_null());

        let (sr2, _, b2) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5575", r#"{"buscar_jefes":true,"iniciar_rally_t1":false,"iniciar_rally_tropas":true,"unirse_rapido":true,"desactivada":false,"preset_tropas":2,"poder_marcha_m":600.0,"collective_id":"srv1","collective_key":"clave-local-s1","server_id":"S1001"}"#),
        ).await;
        assert_eq!(sr2, 200);
        assert!(serde_json::from_str::<Value>(&b2).unwrap()["validacion_error"].is_null());

        let (sr3, _, _) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5555", r#"{"rally_role":"joiner","collective_id":"srv1","collective_key":"clave-local-s1","server_id":"S1001"}"#),
        ).await;
        assert_eq!(sr3, 200);

        let (sr4, _, b4) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5900", r#"{"rally_role":"joiner","collective_id":"srv1","collective_key":"clave-local-s1","server_id":"S2002"}"#),
        ).await;
        assert_eq!(sr4, 200);
        assert!(serde_json::from_str::<Value>(&b4).unwrap()["validacion_error"].as_str().unwrap().contains("Servidor no coincide"));

        // 3. External coordinate import (future iScout API): wrong key -> 403, wrong server -> 400, player -> 400, valid Lv19 -> 200
        let (st_fk, _, _) = http_req(
            addr,
            &post_json("/api/colectivos/srv1/iscout/import", r#"{"collective_key":"mala","server_id":"S1001","boss_type":"Ymir","tier":19,"x":510,"y":520}"#),
        ).await;
        assert_eq!(st_fk, 403);

        let (st_fs, _, _) = http_req(
            addr,
            &post_json("/api/colectivos/srv1/iscout/import", r#"{"collective_key":"clave-local-s1","server_id":"S2002","boss_type":"Ymir","tier":19,"x":510,"y":520}"#),
        ).await;
        assert_eq!(st_fs, 400);

        let (st_pl, _, _) = http_req(
            addr,
            &post_json("/api/colectivos/srv1/iscout/import", r#"{"collective_key":"clave-local-s1","server_id":"S1001","boss_type":"Player Keep","tier":19,"x":510,"y":520}"#),
        ).await;
        assert_eq!(st_pl, 400);

        let (st_ok, _, body_ok) = http_req(
            addr,
            &post_json("/api/colectivos/srv1/iscout/import", r#"{"collective_key":"clave-local-s1","server_id":"S1001","boss_type":"Ymir","tier":19,"x":510,"y":520}"#),
        ).await;
        assert_eq!(st_ok, 200);
        let boss_v: Value = serde_json::from_str(&body_ok).unwrap();
        assert_eq!(boss_v["boss"]["rally_mode"], "high_tier_alliance1_troop");

        // 4. Dry-run simulation confirms combinable capabilities, rejected cross-server account, and per-instance actions
        let (st_sim, _, body_sim) = http_req(addr, &post_json("/api/colectivos/srv1/simular", "{}")).await;
        assert_eq!(st_sim, 200);
        let sim: Value = serde_json::from_str(&body_sim).unwrap();
        assert_eq!(sim["dry_run_only"], true);
        assert!(sim["scouts"].as_array().unwrap().iter().any(|v| v == "TOM Jr"));
        assert!(sim["setters_t1"].as_array().unwrap().iter().any(|v| v == "TOM Jr"));
        assert!(sim["setters_tropas"].as_array().unwrap().iter().any(|v| v == "SANMAN CHEFI"));
        assert!(sim["joiners"].as_array().unwrap().iter().any(|v| v == "TOMAS R3"));
        assert_eq!(sim["rechazadas"][0]["cuenta"], "OTHER_SRV");
        assert_eq!(sim["plan_rango_superior_ejemplo"]["one_troop_only"], true);
        assert_eq!(sim["plan_rango_superior_ejemplo"]["general_t1"], "Nathan Green");
        assert_eq!(sim["plan_rango_superior_ejemplo"]["rally_minutos"], 5);
        assert_eq!(sim["plan_normal_ejemplo"]["one_troop_only"], false);
        let det = sim["detalle_instancias"].as_array().unwrap();
        let tom_det = det.iter().find(|d| d["cuenta"] == "TOM Jr").unwrap();
        assert!(tom_det["si_jefe_rango_superior"].as_str().unwrap().contains("Nathan Green"));
        let chefi_det = det.iter().find(|d| d["cuenta"] == "SANMAN CHEFI").unwrap();
        assert!(chefi_det["si_jefe_normal"].as_str().unwrap().contains("Tropas propias"));

        // 5. Verify GET /api/colectivos never leaks raw key and srv2 queue stays empty
        let (st_list, _, body_list) = http_req(
            addr,
            &format!("GET /api/colectivos HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_list, 200);
        assert!(!body_list.contains("clave-local-s1"));
        let list_v: Value = serde_json::from_str(&body_list).unwrap();
        let srv2 = list_v["colectivos"].as_array().unwrap().iter().find(|c| c["config"]["id"] == "srv2").unwrap();
        assert_eq!(srv2["cola"].as_array().unwrap().len(), 0);

        // 6. ESB key generator + boss selection + copy selection to srv2 (without leaking keys in GET)
        let (st_gen, _, body_gen) = http_req(
            addr,
            &post_json("/api/colectivos/srv1/generar-clave", r#"{"sincronizar_instancias":true}"#),
        ).await;
        assert_eq!(st_gen, 200);
        let gen_v: Value = serde_json::from_str(&body_gen).unwrap();
        let new_k = gen_v["key"].as_str().unwrap();
        assert!(new_k.starts_with("ESB-S1001-"));
        assert_eq!(gen_v["sincronizadas"], 3);

        let (st_sel, _, body_sel) = http_req(
            addr,
            &post_json(
                "/api/colectivos/srv1/seleccion",
                r#"{"seleccion_jefes":{"seleccion_personalizada":true,"jefes_activos":["ymir","cerberus"],"niveles_activos":[5,7,19],"prioridad_manual":[{"boss_type":null,"tier":5,"etiqueta":"Nivel 5"},{"boss_type":null,"tier":7,"etiqueta":"Nivel 7"}]},"margen_seguridad_pct":20.0,"alianza_poder_estimado_m":2000.0,"confirmar_t1_alianza":false}"#,
            ),
        ).await;
        assert_eq!(st_sel, 200);
        let sel_v: Value = serde_json::from_str(&body_sel).unwrap();
        assert_eq!(sel_v["key_stale"], true); // Selection changed -> warns to regenerate key!

        let (st_cp, _, _) = http_req(addr, &post_json("/api/colectivos/srv1/copiar-seleccion/srv2", "{}")).await;
        assert_eq!(st_cp, 200);

        // 7. Per-instance boss selection (SANMAN CHEFI solo semanales <=5), editable catalog, copy, and Simular diagnostics
        let (st_cat_g, _, body_cat) = http_req(
            addr,
            &format!("GET /api/catalogo-jefes HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"),
        ).await;
        assert_eq!(st_cat_g, 200);
        let mut cat_entries: Vec<Value> = serde_json::from_str::<Value>(&body_cat).unwrap()["catalogo"].as_array().unwrap().clone();
        // Edit Fenrir max level to 4 via editable catalog API (Bayard is now a 5-variant boss)
        for e in &mut cat_entries {
            if e["id"] == "fenrir" {
                e["max_nivel"] = json!(4);
                e["confirmado"] = json!(true);
            }
        }
        let (st_cat_s, _, _) = http_req(
            addr,
            &post_json("/api/catalogo-jefes", &serde_json::to_string(&cat_entries).unwrap()),
        ).await;
        assert_eq!(st_cat_s, 200);

        // Clear srv1 queue so Simular uses full multi-category sample (Semanales + Quincenales + Vikingos)
        let _ = http_req(addr, &post_json("/api/colectivos/srv1/cola/limpiar", "{}")).await;

        let (st_ij, _, body_ij) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_5575/jefes",
                r#"{"personalizada":true,"reglas":{"lava_turtle":{"activo":true,"nivel_min":1,"nivel_max":7,"niveles_activos":[1,2,3,4,5],"dificultades":{}},"cerberus":{"activo":true,"nivel_min":1,"nivel_max":5,"niveles_activos":[1,2,3,4,5],"dificultades":{}},"hydra":{"activo":true,"nivel_min":3,"nivel_max":5,"niveles_activos":[3,4,5],"dificultades":{}},"pan_ranged":{"activo":true,"nivel_min":1,"nivel_max":7,"niveles_activos":[1,2,3,4,5,6],"dificultades":{}}},"entidades":{"santa_claus":true,"ares_statue":true}}"#,
            ),
        ).await;
        assert_eq!(st_ij, 200);
        let ij_v: Value = serde_json::from_str(&body_ij).unwrap();
        assert!(ij_v["resumen_jefes"].as_str().unwrap().contains("Rotativos"));
        assert!(ij_v["resumen_jefes"].as_str().unwrap().contains("Hidra [Senior, Legendaria, Épica]"));
        assert!(ij_v["resumen_jefes"].as_str().unwrap().contains("Entidades (2)"));

        // Copy SANMAN CHEFI's selection to TOMAS R3
        let (st_icp, _, _) = http_req(addr, &post_json("/api/instancia/bs_5575/copiar-jefes/bs_5555", "{}")).await;
        assert_eq!(st_icp, 200);

        // Simular must report per-instance accepted (Tortuga Nv.5, Cerbero Épico, Hidra Senior/Épica, Pan Distancia Nv.6)
        // and rejected (Tortuga Nv.6, Hidra Júnior, Pan Tierra Nv.6, Ymir Nv.7, Vikingo)
        let (st_sim2, _, body_sim2) = http_req(addr, &post_json("/api/colectivos/srv1/simular", "{}")).await;
        assert_eq!(st_sim2, 200);
        let sim2: Value = serde_json::from_str(&body_sim2).unwrap();
        let chefi_s2 = sim2["detalle_instancias"].as_array().unwrap().iter().find(|d| d["cuenta"] == "SANMAN CHEFI").unwrap();
        let acc_list = chefi_s2["jefes_aceptados"].as_array().unwrap();
        let rej_list = chefi_s2["jefes_rechazados"].as_array().unwrap();
        assert!(acc_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Tortuga de Lava Nv.5")));
        assert!(acc_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Cerbero (Épico)")));
        assert!(acc_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Hidra (Épica)")));
        assert!(acc_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Pan") && x["jefe"].as_str().unwrap().contains("Distancia")));
        assert!(rej_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Tortuga de Lava Nv.6") && x["motivo"].as_str().unwrap().contains("NO está marcado")));
        assert!(rej_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Hidra (Júnior)")));
        assert!(rej_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Pan") && x["jefe"].as_str().unwrap().contains("Tierra")));
        assert!(rej_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Ymir") && x["motivo"].as_str().unwrap().contains("no está marcado")));
        assert!(rej_list.iter().any(|x| x["jefe"].as_str().unwrap().contains("Vikingo")));
        assert_eq!(chefi_s2["entidades_unirse"].as_array().unwrap().len(), 2);

        // 8. Join rally generals defaults (Nathan Green + Baibars + fallback sin_general) and per-instance override in Simular
        assert_eq!(chefi_s2["general_principal_union"], "Nathan Green");
        assert_eq!(chefi_s2["general_asistente_union"], "Baibars");
        assert_eq!(chefi_s2["fallback_sin_general"], "sin_general");
        assert!(chefi_s2["generales_union_resumen"].as_str().unwrap().contains("Nathan Green"));
        assert!(chefi_s2["generales_union_resumen"].as_str().unwrap().contains("Baibars"));
        assert!(chefi_s2["sim_falta_principal"].as_str().unwrap().contains("sin general"));

        let (st_jg, _, _) = http_req(
            addr,
            &post_json(
                "/api/instancia/rol/bs_5555",
                r#"{"general_principal_union":"Nathan Green","general_asistente_union":"Baibars","fallback_sin_general":"favorito"}"#,
            ),
        ).await;
        assert_eq!(st_jg, 200);
        let (_, _, body_sim3) = http_req(addr, &post_json("/api/colectivos/srv1/simular", "{}")).await;
        let sim3: Value = serde_json::from_str(&body_sim3).unwrap();
        let tomas_s3 = sim3["detalle_instancias"].as_array().unwrap().iter().find(|d| d["cuenta"] == "TOMAS R3").unwrap();
        assert_eq!(tomas_s3["fallback_sin_general"], "favorito");
        assert!(tomas_s3["sim_falta_principal"].as_str().unwrap().contains("favorito"));

        // 9. Recolección per-instance API: save resources/levels 10..18 + Reina Jindeok + Cayo Mario, copy, and dry-run Simular
        let (st_g_save, _, body_g_save) = http_req(
            addr,
            &post_json(
                "/api/recoleccion/bs_5555",
                r#"{"activa":true,"por_vuelta":3,"preset":3,"marchas_totales":5,"reserva_marchas_rally":2,"general_principal":"Reina Jindeok","sustituta_principal":"Constanza I","general_asistente":"Cayo Mario","fallback_sin_general":"sin_general","prioridad_recursos":["mineral","madera","piedra","comida"],"prioridad_nivel":"mayor_a_menor","niveles_por_recurso":{"mineral":[10,12,15,18],"madera":[10,11,12,13,14,15,16,17,18],"piedra":[10,11,12],"comida":[10,15]},"no_interferir_rallies":true,"no_interferir_burbuja":true}"#,
            ),
        ).await;
        assert_eq!(st_g_save, 200);
        let gs_v: Value = serde_json::from_str(&body_g_save).unwrap();
        assert!(gs_v["resumen_recoleccion"].as_str().unwrap().contains("Reina Jindeok"));

        let (st_g_cp, _, _) = http_req(addr, &post_json("/api/recoleccion/bs_5555/copiar/bs_5575", "{}")).await;
        assert_eq!(st_g_cp, 200);

        let (st_g_sim, _, body_g_sim) = http_req(addr, &post_json("/api/recoleccion/simular", "{}")).await;
        assert_eq!(st_g_sim, 200);
        let gsim: Value = serde_json::from_str(&body_g_sim).unwrap();
        assert_eq!(gsim["dry_run_only"], true);
        let rep_tomas = gsim["reportes"].as_array().unwrap().iter().find(|r| r["cuenta"] == "TOMAS R3").unwrap();
        assert_eq!(rep_tomas["marchas_para_recoleccion"], 3);
        assert!(rep_tomas["sim_si_falta_jindeok"].as_str().unwrap().contains("Constanza I"));
        assert_eq!(rep_tomas["marchas_simuladas"][0]["recurso_id"], "mineral");
        assert_eq!(rep_tomas["marchas_simuladas"][0]["nivel"], 18);

        // 10. Three-option collective assignment: "En blanco / Sin colectivo" excludes account from collective & copy,
        //     appears in Simular under sin_colectivo with reason, and auto-applies local key when reassigned!
        let (st_blk, _, body_blk) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5555", r#"{"collective_id":""}"#),
        ).await;
        assert_eq!(st_blk, 200);
        let blk_v: Value = serde_json::from_str(&body_blk).unwrap();
        assert!(blk_v["validacion_error"].is_null());

        // Copy to collective srv1 must NOT touch the Sin colectivo account (bs_5555)
        let (st_cp_col, _, body_cp_col) = http_req(
            addr,
            &post_json("/api/instancia/bs_5575/copiar-jefes-colectivo/srv1", "{}"),
        ).await;
        assert_eq!(st_cp_col, 200);
        // Only bs_5635 (TOM Jr) and bs_5900 (OTHER_SRV) are in srv1 besides bs_5575; bs_5555 is excluded!
        assert_eq!(serde_json::from_str::<Value>(&body_cp_col).unwrap()["actualizadas"], 2);

        // Simular srv1 lists TOMAS R3 under sin_colectivo with explicit reason and NOT in detalle_instancias
        let (st_sim_blk, _, body_sim_blk) = http_req(addr, &post_json("/api/colectivos/srv1/simular", "{}")).await;
        assert_eq!(st_sim_blk, 200);
        let sim_blk: Value = serde_json::from_str(&body_sim_blk).unwrap();
        assert!(!sim_blk["detalle_instancias"].as_array().unwrap().iter().any(|d| d["cuenta"] == "TOMAS R3"));
        let sc_arr = sim_blk["sin_colectivo"].as_array().unwrap();
        assert!(sc_arr.iter().any(|x| x["cuenta"] == "TOMAS R3" && x["estado"] == "Sin colectivo" && x["motivo"].as_str().unwrap().contains("Sin colectivo")));

        // Reassigning by server/collective id ("srv1") auto-applies local PC key without passing collective_key!
        let (st_re, _, body_re) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5555", r#"{"collective_id":"srv1"}"#),
        ).await;
        assert_eq!(st_re, 200);
        assert!(serde_json::from_str::<Value>(&body_re).unwrap()["validacion_error"].is_null());

        // 11. Independent dual boss lists (Lista A Unirse vs Lista B Autosetter), copy between lists, and dual Simular
        let (st_lu, _, _) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_5575/jefes?lista=unirse",
                r#"{"personalizada":true,"reglas":{"ymir":{"activo":true,"nivel_min":1,"nivel_max":7,"niveles_activos":[7],"dificultades":{}}}}"#,
            ),
        ).await;
        assert_eq!(st_lu, 200);
        let (st_ls, _, _) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_5575/jefes?lista=autosetter",
                r#"{"personalizada":true,"reglas":{"cerberus":{"activo":true,"nivel_min":1,"nivel_max":5,"niveles_activos":[5],"dificultades":{}}}}"#,
            ),
        ).await;
        assert_eq!(st_ls, 200);

        let (st_sim_dual, _, body_sim_dual) = http_req(addr, &post_json("/api/colectivos/srv1/simular", "{}")).await;
        assert_eq!(st_sim_dual, 200);
        let sdual: Value = serde_json::from_str(&body_sim_dual).unwrap();
        let chefi_d = sdual["detalle_instancias"].as_array().unwrap().iter().find(|d| d["cuenta"] == "SANMAN CHEFI").unwrap();
        // Lista A (Unirse) accepts Ymir 7 and rejects Cerbero 5
        assert!(chefi_d["unirse_aceptados"].as_array().unwrap().iter().any(|x| x["jefe"].as_str().unwrap().contains("Ymir")));
        assert!(chefi_d["unirse_rechazados"].as_array().unwrap().iter().any(|x| x["jefe"].as_str().unwrap().contains("Cerbero") && x["motivo"].as_str().unwrap().contains("[Lista Unirse]")));
        // Lista B (Matar en rallies) accepts Cerbero 5 and rejects Ymir 7
        assert!(chefi_d["setter_aceptados"].as_array().unwrap().iter().any(|x| x["jefe"].as_str().unwrap().contains("Cerbero")));
        assert!(chefi_d["setter_rechazados"].as_array().unwrap().iter().any(|x| x["jefe"].as_str().unwrap().contains("Ymir") && x["motivo"].as_str().unwrap().contains("[Lista Matar en rallies]")));

        // Copy Lista A (Unirse) -> Lista B (Autosetter) on SANMAN CHEFI
        let (st_cbl, _, body_cbl) = http_req(
            addr,
            &post_json("/api/instancia/bs_5575/jefes/copiar-lista", r#"{"desde":"unirse","hacia":"autosetter"}"#),
        ).await;
        assert_eq!(st_cbl, 200);
        let cbl_v: Value = serde_json::from_str(&body_cbl).unwrap();
        assert!(cbl_v["resumen_jefes_setter"].as_str().unwrap().contains("Ymir"));

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn boss_selection_preset_save_persist_and_apply_all_or_selected() {
        let tmp = std::env::temp_dir().join(format!("arista_preset_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        let store = tmp.join("accounts_rust.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));
        let eng = BotEngine::new_with_keys_path(store.clone(), keys_file.clone(), tmp.join("tpl"), ocr.clone(), None);
        {
            let mut st = eng.state.write().await;
            st.accounts.clear();
            st.runtime.clear();
            st.config.dry_run = true;
            let mut col = CollectiveConfig::default();
            col.id = "srv397".into();
            col.nombre = "Servidor 397".into();
            col.server_id = "397".into();
            col.key = "clave-local-397".into();
            st.collectives.insert(col.id.clone(), col);

            for (id, nombre, port, col_id, srv, preset_num, gather_on, shield_h, poder) in [
                ("bs_1", "ORIGEN", 5575u16, Some("srv397"), "397", 2u8, false, 3.0f64, 250.0f64),
                ("bs_2", "CUENTA_B", 5585, Some("srv397"), "397", 4, true, 4.5, 180.0),
                ("bs_3", "CUENTA_C", 5595, None, "", 6, true, 6.0, 95.0),
            ] {
                let mut acc = AccountConfig {
                    id: id.into(),
                    nombre: nombre.into(),
                    device: format!("127.0.0.1:{port}"),
                    puerto: port,
                    rol: RoleProfile::Farm,
                    evony_pkg: "com.topgamesinc.evony".into(),
                    width: 540,
                    height: 960,
                    modo: "rally".into(),
                    corriendo: false,
                    tareas: AccountTasks::default(),
                    rally_role: InstanceRole::Joiner,
                    capabilities: InstanceCapabilities {
                        buscar_jefes: id == "bs_1",
                        iniciar_rally_t1: false,
                        iniciar_rally_tropas: id == "bs_1",
                        unirse_rapido: true,
                        desactivada: false,
                        poder_marcha_m: poder,
                        ..Default::default()
                    },
                    collective_id: col_id.map(String::from),
                    collective_key: if col_id.is_some() { "clave-local-397".into() } else { String::new() },
                    server_id: srv.into(),
                    seleccion_jefes: Default::default(),
                    seleccion_jefes_unirse: Default::default(),
                    seleccion_jefes_setter: Default::default(),
                    listas_jefes_migradas: true,
                    perfil_actualizado_en: String::new(),
                };
                acc.tareas.rally.preset = preset_num;
                acc.tareas.recolectar.activa = gather_on;
                acc.tareas.escudo.horas_antes = shield_h;
                st.accounts.insert(id.into(), acc);
            }
        }

        let token = "preset-test-token-1234567890".to_string();
        let auth = PanelAuth::from_token(token.clone(), tmp.join("panel-token.txt"));
        let app = build_router(eng.clone(), auth);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let post_json = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };

        // 1. Applying before any preset exists returns 400
        let (st_empty, _, _) = http_req(addr, &post_json("/api/jefes-preestablecida/aplicar", r#"{"todas":true}"#)).await;
        assert_eq!(st_empty, 400);

        // 2. Configure distinct lists on ORIGEN (bs_1)
        let (st_u, _, _) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_1/jefes?lista=unirse",
                r#"{"personalizada":true,"reglas":{"lava_turtle":{"activo":true,"nivel_min":4,"nivel_max":7,"niveles_activos":[4,5,6,7],"dificultades":{}},"cerberus":{"activo":true,"nivel_min":3,"nivel_max":5,"niveles_activos":[3,4,5],"dificultades":{}}}}"#,
            ),
        ).await;
        assert_eq!(st_u, 200);
        let (st_m, _, _) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_1/jefes?lista=matar",
                r#"{"personalizada":true,"reglas":{"kamaitachi":{"activo":true,"nivel_min":12,"nivel_max":12,"niveles_activos":[12],"dificultades":{}},"fafnir":{"activo":true,"nivel_min":13,"nivel_max":13,"niveles_activos":[13],"dificultades":{}}}}"#,
            ),
        ).await;
        assert_eq!(st_m, 200);

        // 3. Save ORIGEN as persistent preset
        let (st_save, _, body_save) = http_req(addr, &post_json("/api/jefes-preestablecida/guardar/bs_1", "{}")).await;
        assert_eq!(st_save, 200);
        let sv: Value = serde_json::from_str(&body_save).unwrap();
        assert_eq!(sv["seleccion_jefes_preestablecida"]["configurada"], true);
        assert_eq!(sv["seleccion_jefes_preestablecida"]["origen_cuenta"], "ORIGEN");
        assert_eq!(sv["seleccion_jefes_preestablecida"]["unirse_jefes"], 2);
        assert_eq!(sv["seleccion_jefes_preestablecida"]["unirse_niveles"], 7);
        assert_eq!(sv["seleccion_jefes_preestablecida"]["matar_jefes"], 2);
        assert_eq!(sv["seleccion_jefes_preestablecida"]["matar_niveles"], 2);

        // 4. Saving general config must NOT wipe the preset
        let (st_cfg, _, _) = http_req(
            addr,
            &post_json("/api/config", r#"{"intervalo_segundos":25,"svs":true,"idioma_juego":"es","dry_run":true}"#),
        ).await;
        assert_eq!(st_cfg, 200);

        // 5. Apply preset to ONLY bs_2 (selected subset)
        let (st_sel, _, body_sel) = http_req(
            addr,
            &post_json("/api/jefes-preestablecida/aplicar", r#"{"todas":false,"instancias":["bs_2"]}"#),
        ).await;
        assert_eq!(st_sel, 200);
        let sel_v: Value = serde_json::from_str(&body_sel).unwrap();
        assert_eq!(sel_v["aplicadas"], 1);
        {
            let st = eng.state.read().await;
            assert_eq!(st.accounts["bs_2"].seleccion_jefes_unirse, st.accounts["bs_1"].seleccion_jefes_unirse);
            assert_eq!(st.accounts["bs_2"].seleccion_jefes_setter, st.accounts["bs_1"].seleccion_jefes_setter);
            // bs_3 must still be untouched
            assert!(!st.accounts["bs_3"].seleccion_jefes_unirse.personalizada);
            assert!(!st.accounts["bs_3"].seleccion_jefes_setter.personalizada);
        }

        // 6. Apply preset to ALL instances and verify NO other settings changed
        let (st_all, _, body_all) = http_req(
            addr,
            &post_json("/api/jefes-preestablecida/aplicar", r#"{"todas":true}"#),
        ).await;
        assert_eq!(st_all, 200);
        assert_eq!(serde_json::from_str::<Value>(&body_all).unwrap()["aplicadas"], 3);

        // 7. Reload from disk into a fresh BotEngine to confirm full persistence & zero side effects
        let reloaded = BotEngine::new_with_keys_path(store.clone(), keys_file.clone(), tmp.join("tpl"), ocr, None);
        {
            let st = reloaded.state.read().await;
            let preset = st.seleccion_jefes_preestablecida.as_ref().expect("persisted preset");
            assert_eq!(preset.origen_cuenta, "ORIGEN");
            for id in ["bs_1", "bs_2", "bs_3"] {
                assert_eq!(st.accounts[id].seleccion_jefes_unirse, preset.unirse);
                assert_eq!(st.accounts[id].seleccion_jefes_setter, preset.matar);
            }
            // Verify non-boss settings were NEVER touched
            assert_eq!(st.accounts["bs_2"].collective_id.as_deref(), Some("srv397"));
            assert_eq!(st.accounts["bs_2"].tareas.rally.preset, 4);
            assert!(st.accounts["bs_2"].tareas.recolectar.activa);
            assert_eq!(st.accounts["bs_2"].tareas.escudo.horas_antes, 4.5);
            assert_eq!(st.accounts["bs_2"].capabilities.poder_marcha_m, 180.0);
            assert!(!st.accounts["bs_2"].capabilities.buscar_jefes);
            assert_eq!(st.accounts["bs_3"].collective_id, None);
            assert_eq!(st.accounts["bs_3"].tareas.rally.preset, 6);
            assert!(st.accounts["bs_3"].tareas.recolectar.activa);
            assert_eq!(st.accounts["bs_3"].tareas.escudo.horas_antes, 6.0);
        }

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn full_profile_preset_black_market_and_kill_troops_end_to_end() {
        let tmp = std::env::temp_dir().join(format!("arista_full_profile_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        let store = tmp.join("accounts_rust.json");
        let keys_file = tmp.join("collective-keys.json");
        let ocr = OcrWorker::new(PathBuf::from("python"), tmp.join("none.py"), tmp.join("tmp"));
        let eng = BotEngine::new_with_keys_path(store.clone(), keys_file.clone(), tmp.join("tpl"), ocr.clone(), None);
        {
            let mut st = eng.state.write().await;
            st.accounts.clear();
            st.runtime.clear();
            st.config.dry_run = true;
            for (cid, srv, key) in [("srv239", "239", "K239"), ("srv397", "397", "K397")] {
                let mut col = CollectiveConfig::default();
                col.id = cid.into();
                col.nombre = format!("Colectivo {srv}");
                col.server_id = srv.into();
                col.key = key.into();
                col.margen_seguridad_pct = 15.0;
                st.collectives.insert(col.id.clone(), col);
            }
            for (id, nombre, port, col_id, srv, key, shield_tipo, shield_h) in [
                ("bs_5585", "SNDMAN TOM", 5585u16, Some("srv239"), "239", "K239", "3d", 3.0f64),
                ("bs_5575", "SANMAN CHEFI", 5575, Some("srv397"), "397", "K397", "24h", 4.5),
            ] {
                let mut acc = AccountConfig {
                    id: id.into(),
                    nombre: nombre.into(),
                    device: format!("127.0.0.1:{port}"),
                    puerto: port,
                    rol: RoleProfile::Farm,
                    evony_pkg: "com.topgamesinc.evony".into(),
                    width: 540,
                    height: 960,
                    modo: "rally".into(),
                    corriendo: false,
                    tareas: AccountTasks::default(),
                    rally_role: InstanceRole::Joiner,
                    capabilities: InstanceCapabilities::default(),
                    collective_id: col_id.map(String::from),
                    collective_key: key.into(),
                    server_id: srv.into(),
                    seleccion_jefes: Default::default(),
                    seleccion_jefes_unirse: Default::default(),
                    seleccion_jefes_setter: Default::default(),
                    listas_jefes_migradas: true,
                    perfil_actualizado_en: String::new(),
                };
                acc.tareas.escudo.tipo = shield_tipo.into();
                acc.tareas.escudo.horas_antes = shield_h;
                st.accounts.insert(id.into(), acc);
            }
        }

        let token = "full-profile-test-token-12345".to_string();
        let auth = PanelAuth::from_token(token.clone(), tmp.join("panel-token.txt"));
        let app = build_router(eng.clone(), auth);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let post_json = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };

        // 1. Configure Black Market on SNDMAN TOM (item marked, compras_activas=false -> stays disabled!)
        let (st_bm, _, body_bm) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_5585/mercado-negro",
                r#"{"activa":true,"compras_activas":false,"solo_con_recursos":true,"articulos":{"comida_rss":true,"madera_rss":true,"estamina":false},"max_gemas_dia":0,"cada_horas":2.0}"#,
            ),
        ).await;
        assert_eq!(st_bm, 200);
        let bm_v: Value = serde_json::from_str(&body_bm).unwrap();
        assert_eq!(bm_v["mercado"]["activa"], false);
        assert_eq!(bm_v["mercado"]["compras_activas"], false);
        assert!(!bm_v["perfil_actualizado_en"].as_str().unwrap().is_empty());

        // 2. Configure Kill-in-Rallies troops on SNDMAN TOM for Ymir (weak troops to verify power block)
        let (st_tm, _, body_tm) = http_req(
            addr,
            &post_json(
                "/api/instancia/bs_5585/tropas-matar",
                r#"{"clave":"ymir","regla":{"activo":true,"caballos":150000,"nivel_caballos":12,"arqueros":20000,"nivel_arqueros":11,"tierra":10000,"nivel_tierra":10,"general_principal":"Martinus","general_asistente":"Roland"}}"#,
            ),
        ).await;
        assert_eq!(st_tm, 200);
        let tm_v: Value = serde_json::from_str(&body_tm).unwrap();
        assert!(tm_v["poder_estimado_m"].as_f64().unwrap() > 0.0);

        // Enable iniciar_rally_tropas + Ymir 7 in Matar list on SNDMAN TOM and simulate srv239
        let (st_rol, _, _) = http_req(
            addr,
            &post_json("/api/instancia/rol/bs_5585", r#"{"iniciar_rally_tropas":true,"unirse_rapido":true,"poder_marcha_m":500.0}"#),
        ).await;
        assert_eq!(st_rol, 200);
        let (st_bm2, _, _) = http_req(
            addr,
            &post_json("/api/instancia/bs_5585/jefes?lista=matar", r#"{"personalizada":true,"reglas":{"ymir":{"activo":true,"nivel_min":3,"nivel_max":7,"niveles_activos":[7],"dificultades":{}}}}"#),
        ).await;
        assert_eq!(st_bm2, 200);

        let (st_sim, _, body_sim) = http_req(addr, &post_json("/api/colectivos/srv239/simular", "{}")).await;
        assert_eq!(st_sim, 200);
        let sim_v: Value = serde_json::from_str(&body_sim).unwrap();
        let snd = sim_v["detalle_instancias"].as_array().unwrap().iter().find(|d| d["cuenta"] == "SNDMAN TOM").unwrap();
        assert!(snd["setter_rechazados"].as_array().unwrap().iter().any(|x| x["jefe"].as_str().unwrap().contains("Ymir") && x["motivo"].as_str().unwrap().contains("NO se manda marcha")));

        // 3. Save SNDMAN TOM as full profile preset and apply full profile to ALL instances
        let (st_gp, _, _) = http_req(addr, &post_json("/api/perfil-preestablecido/guardar/bs_5585", "{}")).await;
        assert_eq!(st_gp, 200);
        let (st_ap, _, body_ap) = http_req(addr, &post_json("/api/perfil-preestablecido/aplicar", r#"{"todas":true}"#)).await;
        assert_eq!(st_ap, 200);
        let ap_v: Value = serde_json::from_str(&body_ap).unwrap();
        assert_eq!(ap_v["aplicadas"], 2);
        assert_eq!(ap_v["alcance"], "perfil_completo");

        // 4. Reload from disk and verify SANMAN CHEFI got the full profile while keeping identity/collective/keys/bubble
        //    and that collectives srv239/srv397 persisted with their exact local keys in collective-keys.json (not accounts_rust.json).
        let raw_accounts = std::fs::read_to_string(&store).unwrap();
        assert!(!raw_accounts.contains("K239") && !raw_accounts.contains("K397"));
        assert!(keys_file.is_file());
        let reloaded = BotEngine::new_with_keys_path(store.clone(), keys_file.clone(), tmp.join("tpl"), ocr, None);
        {
            let st = reloaded.state.read().await;
            assert_eq!(st.collectives.len(), 2);
            assert_eq!(st.collectives.get("srv239").map(|c| c.key.as_str()), Some("K239"));
            assert_eq!(st.collectives.get("srv397").map(|c| c.key.as_str()), Some("K397"));
            let chefi = &st.accounts["bs_5575"];
            assert_eq!(chefi.nombre, "SANMAN CHEFI");
            assert_eq!(chefi.puerto, 5575);
            assert_eq!(chefi.collective_id.as_deref(), Some("srv397"));
            assert_eq!(chefi.collective_key, "K397");
            assert_eq!(chefi.server_id, "397");
            assert_eq!(chefi.tareas.escudo.tipo, "24h");
            assert_eq!(chefi.tareas.escudo.horas_antes, 4.5);
            assert_eq!(chefi.tareas.boss_hunt.tropas_matar["ymir"].caballos, 150000);
            assert_eq!(chefi.tareas.mercado.articulos.get("comida_rss"), Some(&true));
            assert!(!chefi.tareas.mercado.compras_activas);
            assert!(!chefi.tareas.mercado.activa);
            assert!(chefi.capabilities.iniciar_rally_tropas);
            assert!(!chefi.perfil_actualizado_en.is_empty());
        }

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn panel_html_has_selection_and_pickup_tabs_and_no_external_program_or_seasonal_labels() {
        assert!(INDEX_HTML.contains("Buscador de entidades"));
        assert!(INDEX_HTML.contains("Recoger entidades"));
        assert!(INDEX_HTML.contains("Todos los jefes"));
        assert!(!INDEX_HTML.contains("Temporada / Especial"));
        assert!(!INDEX_HTML.contains("evento especial de temporada"));
        for forbidden in ["ESB", "Pandora", "iScout", "BlueStacks"] {
            assert!(
                !INDEX_HTML.contains(forbidden),
                "ui.html must not allude to external program '{forbidden}'"
            );
            assert!(
                !MOBILE_HTML.contains(forbidden),
                "mobile.html must not allude to external program '{forbidden}'"
            );
        }
    }
}
