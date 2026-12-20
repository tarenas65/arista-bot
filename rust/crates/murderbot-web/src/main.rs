#![cfg_attr(windows, windows_subsystem = "windows")]

//! Arista Bot Control Center — Native Axum HTTP server (`http://127.0.0.1:8800`)
//! featuring Ant Design 5 dark theme, Role Profiles, Boss Hunter / Rally Setter,
//! SvS Mode, T1 Horse Calculator, Visual Template Cropper, and Live Native ADB TCP Screenshots.

use axum::{
    extract::{Path as AxPath, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Json},
    routing::{get, post},
    Router,
};
use chrono::Local;
use murderbot_core::{
    engine::BotEngine,
    models::{AccountConfig, AccountTasks, GlobalConfig, RoleProfile},
    ocr_worker::OcrWorker,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;

const INDEX_HTML: &str = include_str!("ui.html");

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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .init();

    let repo_root = resolve_repo_root();
    let python_bin = resolve_python_bin(&repo_root);
    let log_file = repo_root.join("arista-errors.log");

    // Capture any unexpected panic into arista-errors.log since we run without a console window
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

    // Bind first: if Arista Bot is already running in background, just open the dashboard and exit cleanly
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(_) => {
            if !args.iter().any(|a| a == "--no-browser") {
                open_browser_silent(&url);
            }
            return Ok(());
        }
    };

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

    if args.iter().any(|a| a == "--live") {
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

    let app = Router::new()
        .route("/", get(index_handler))
        .route("/api/estado", get(api_estado))
        .route("/api/config", post(api_config))
        .route("/api/todas/:accion", post(api_todas))
        .route("/api/accion/:accion/:id", post(api_accion))
        .route("/api/modo/:id/:modo", post(api_modo))
        .route("/api/rol/:id/:rol", post(api_rol))
        .route("/api/tareas/:id", post(api_tareas))
        .route("/api/aplicar_granjas", post(api_aplicar_granjas))
        .route("/api/probar/:id", post(api_probar))
        .route("/api/detectar", post(api_detectar))
        .route("/api/agregar", post(api_agregar))
        .route("/api/borrar/:id", post(api_borrar))
        .route("/api/shot/:port", get(api_shot))
        .route("/api/recortar", post(api_recortar))
        .with_state(engine);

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

async fn index_handler() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn api_estado(State(eng): State<BotEngine>) -> Json<Value> {
    let st = eng.state.read().await;
    let now = Local::now().timestamp();
    let mut insts: Vec<Value> = st
        .accounts
        .values()
        .map(|a| {
            let rt = st.runtime.get(&a.id).cloned().unwrap_or_default();
            json!({
                "config": a,
                "runtime": rt,
            })
        })
        .collect();
    insts.sort_by_key(|v| v["config"]["puerto"].as_u64().unwrap_or(0));
    let logs: Vec<_> = st.logs.iter().take(120).cloned().collect();
    Json(json!({
        "engine": "Rust (Tokio + Native ADB TCP)",
        "uptime_seg": (now - st.started_at).max(0),
        "config": st.config,
        "instancias": insts,
        "registro": logs,
    }))
}

async fn api_config(State(eng): State<BotEngine>, Json(cfg): Json<GlobalConfig>) -> Json<Value> {
    {
        let mut st = eng.state.write().await;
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

async fn api_todas(State(eng): State<BotEngine>, AxPath(accion): AxPath<String>) -> Json<Value> {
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
    Json(json!({ "ok": true }))
}

async fn api_accion(
    State(eng): State<BotEngine>,
    AxPath((accion, id)): AxPath<(String, String)>,
) -> Json<Value> {
    let run = accion == "iniciar";
    let now = Local::now().timestamp();
    let nombre = {
        let mut st = eng.state.write().await;
        let n = st.accounts.get(&id).map(|a| a.nombre.clone()).unwrap_or_else(|| id.clone());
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
    Json(json!({ "ok": true }))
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
        a.tareas = tareas;
        a.nombre.clone()
    };
    eng.save_store().await;
    eng.log(&nombre, "✔ Ajustes guardados").await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct FarmRallyTpl {
    preset: u8,
    por_vuelta: u8,
    reserva_marchas: u8,
    tropa_t1: String,
    solo_jefes: bool,
}

async fn api_aplicar_granjas(
    State(eng): State<BotEngine>,
    Json(tpl): Json<FarmRallyTpl>,
) -> Json<Value> {
    let count = {
        let mut st = eng.state.write().await;
        let mut n = 0usize;
        for acc in st.accounts.values_mut() {
            if acc.rol == RoleProfile::Farm {
                acc.tareas.rally.activa = true;
                acc.tareas.rally.preset = tpl.preset;
                acc.tareas.rally.por_vuelta = tpl.por_vuelta;
                acc.tareas.rally.reserva_marchas = tpl.reserva_marchas;
                acc.tareas.rally.tropa_t1 = tpl.tropa_t1.clone();
                acc.tareas.rally.solo_jefes = tpl.solo_jefes;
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

async fn api_detectar(State(eng): State<BotEngine>) -> Json<Value> {
    let insts = murderbot_adb::discover_bluestacks(None, true);
    let eng_c = eng.clone();
    tokio::spawn(async move {
        eng_c.refresh_all_parallel().await;
    });
    Json(json!({ "ok": true, "instancias": insts }))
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
