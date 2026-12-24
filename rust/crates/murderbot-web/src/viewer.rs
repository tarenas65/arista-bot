//! Separate loopback service for the private phone viewer. No management routes.
use super::*;
use murderbot_adb::AdbClient;
use std::{sync::Arc,collections::HashMap,time::{Instant,Duration}};
use tokio::sync::{Mutex,Semaphore};
#[derive(Clone)]
struct Viewer{
    eng:BotEngine,
    budget:Arc<Semaphore>,
    cache:Arc<Mutex<HashMap<u16,Instant>>>,
}
pub async fn start(eng:BotEngine)->anyhow::Result<()>{
    let addr=SocketAddr::from(([127,0,0,1],18801));
    let listener=tokio::net::TcpListener::bind(addr).await?;
    let path=auth::default_token_path().with_file_name("visor-token.txt");
    let gate=PanelAuth::load_or_create_at(path)?;
    let login=Router::new()
        .route("/login",get(auth::login_page_handler))
        .route("/auth/login",post(auth::login_submit_handler))
        .route("/auth/logout",post(auth::logout_handler)).with_state(gate.clone());
    let app=Router::new()
        .route("/",get(page)).route("/m",get(page))
        .route("/api/vista",get(status)).route("/api/vista/:port",get(screen))
        .with_state(Viewer{eng,budget:Arc::new(Semaphore::new(3)),cache:Default::default()})
        .merge(login).layer(middleware::from_fn_with_state(gate,auth::require_auth));
    tokio::spawn(async move{let _=axum::serve(listener,app).await;});
    Ok(())
}
async fn page()->Html<&'static str>{Html(include_str!("viewer.html"))}
async fn status(State(v):State<Viewer>)->Json<Value>{
    let st=v.eng.state.read().await;
    let mut res=Vec::new();
    for a in st.accounts.values(){
        let r=st.runtime.get(&a.id);
        res.push(json!({"nombre":a.nombre,"puerto":a.puerto,"activa":a.corriendo,"simulacion":st.config.dry_run,
            "estado":r.map(|rt|rt.estado.as_str()),"burbuja":r.and_then(|rt|rt.shield_until),
            "estamina":r.and_then(|rt|rt.estamina_actual),"uniones":r.map(|rt|[rt.rallies_hoy,rt.rallies_total]),
            "victorias":r.map(|rt|[rt.jefes_hoy,rt.jefes_total]),"hora":r.map(|rt|rt.updated_at.as_str())}));
    }
    res.sort_by_key(|r|r["puerto"].as_u64());
    Json(json!(res))
}
async fn foreground(cli:&AdbClient)->bool{
    cli.shell("dumpsys window windows | grep mCurrentFocus").await.is_ok_and(|s|s.contains("com.topgamesinc.evony/"))
}
async fn screen(State(v):State<Viewer>,AxPath(port):AxPath<u16>)->axum::response::Response{
    let device=format!("127.0.0.1:{port}");
    if !v.eng.state.read().await.accounts.values().any(|a| a.puerto==port && a.device==device && a.evony_pkg=="com.topgamesinc.evony"){
        return StatusCode::NOT_FOUND.into_response()
    }
    {
        let mut last=v.cache.lock().await;
        if last.get(&port).is_some_and(|t|t.elapsed()<Duration::from_secs(3)){return StatusCode::TOO_MANY_REQUESTS.into_response()}
        last.insert(port,Instant::now());
    }
    let job=async{
        let _permit=v.budget.acquire().await.ok()?;
        let cli=AdbClient::new(device);
        if !foreground(&cli).await{return None}
        let f=cli.screencap_raw().await.ok()?;
        if !foreground(&cli).await{return None}
        f.to_jpeg(68).ok()
    };
    match tokio::time::timeout(Duration::from_secs(22),job).await{
        Ok(Some(jpeg))=>([(header::CONTENT_TYPE,"image/jpeg"),(header::CACHE_CONTROL,"private, no-store")],jpeg).into_response(),
        _=>StatusCode::SERVICE_UNAVAILABLE.into_response()
    }
}
