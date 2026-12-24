//! Minimal, self-contained token authentication for the Arista Bot web panel.
//!
//! Stores a randomly generated secret outside the repository (default:
//! `%LOCALAPPDATA%\AristaBot\panel-token.txt`) with user-only ACL permissions
//! on Windows. Never logs or prints the secret value.

use anyhow::{Context, Result};
use axum::{
    extract::{Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const COOKIE_NAME: &str = "arista_auth";
const SESSION_DOMAIN_SEP: &[u8] = b"arista-panel-session-v1:";
const MAX_FAILED_PER_MIN: usize = 8;

#[derive(Clone)]
pub struct PanelAuth {
    inner: Arc<PanelAuthInner>,
}

struct PanelAuthInner {
    token: String,
    session_cookie: String,
    token_path: PathBuf,
    failures: Mutex<Vec<Instant>>,
}

impl PanelAuth {
    /// Load the token from `ARISTA_TOKEN_FILE` or `%LOCALAPPDATA%\AristaBot\panel-token.txt`.
    /// Creates a new cryptographically random token with restricted permissions if missing.
    pub fn load_or_create() -> Result<Self> {
        let path = default_token_path();
        Self::load_or_create_at(path)
    }

    pub fn load_or_create_at(path: PathBuf) -> Result<Self> {
        let token = load_or_create_token_file(&path)?;
        Ok(Self::from_token(token, path))
    }

    pub fn from_token(token: String, token_path: PathBuf) -> Self {
        let session_cookie = derive_session_cookie(&token);
        Self {
            inner: Arc::new(PanelAuthInner {
                token,
                session_cookie,
                token_path,
                failures: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn token_path(&self) -> &Path {
        &self.inner.token_path
    }

    pub fn is_authorized(&self, headers: &HeaderMap) -> bool {
        if let Some(auth_val) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
            let trimmed = auth_val.trim();
            if let Some(bearer) = trimmed
                .strip_prefix("Bearer ")
                .or_else(|| trimmed.strip_prefix("bearer "))
            {
                if constant_time_eq(bearer.trim().as_bytes(), self.inner.token.as_bytes()) {
                    return true;
                }
            }
            if let Some(basic) = trimmed
                .strip_prefix("Basic ")
                .or_else(|| trimmed.strip_prefix("basic "))
            {
                if let Some(decoded) = decode_base64_str(basic.trim()) {
                    let candidate = decoded
                        .split_once(':')
                        .map(|(_, pass)| pass)
                        .unwrap_or(decoded.as_str());
                    if constant_time_eq(candidate.as_bytes(), self.inner.token.as_bytes()) {
                        return true;
                    }
                }
            }
        }

        for cookie_hdr in headers.get_all(header::COOKIE) {
            if let Ok(raw) = cookie_hdr.to_str() {
                for part in raw.split(';') {
                    if let Some((k, v)) = part.trim().split_once('=') {
                        if k.trim() == COOKIE_NAME
                            && constant_time_eq(
                                v.trim().as_bytes(),
                                self.inner.session_cookie.as_bytes(),
                            )
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    async fn check_rate_limit(&self) -> bool {
        let mut guard = self.inner.failures.lock().await;
        let now = Instant::now();
        guard.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        guard.len() < MAX_FAILED_PER_MIN
    }

    async fn record_failure(&self) {
        let mut guard = self.inner.failures.lock().await;
        let now = Instant::now();
        guard.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        guard.push(now);
    }

    fn verify_token(&self, candidate: &str) -> bool {
        constant_time_eq(candidate.trim().as_bytes(), self.inner.token.as_bytes())
    }

    fn build_session_cookie(&self, secure: bool) -> String {
        let sec = if secure { "; Secure" } else { "" };
        format!(
            "{COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000{sec}",
            self.inner.session_cookie
        )
    }

    fn build_clear_cookie(secure: bool) -> String {
        let sec = if secure { "; Secure" } else { "" };
        format!("{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{sec}")
    }
}

pub fn default_token_path() -> PathBuf {
    if let Ok(v) = std::env::var("ARISTA_TOKEN_FILE") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("AristaBot")
                .join("panel-token.txt");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("AppData")
                .join("Local")
                .join("AristaBot")
                .join("panel-token.txt");
        }
    }
    std::env::temp_dir().join("AristaBot").join("panel-token.txt")
}

pub fn load_or_create_token_file(path: &Path) -> Result<String> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 8 {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("No se pudo crear la carpeta {:?}", parent))?;
        restrict_permissions(parent, true);
    }
    let token = generate_token()?;
    std::fs::write(path, format!("{token}\n"))
        .with_context(|| format!("No se pudo guardar el token en {:?}", path))?;
    restrict_permissions(path, false);
    Ok(token)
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
        format!("{user}:(R,W)")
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

pub fn generate_token() -> Result<String> {
    let mut raw = [0u8; 24];
    fill_random_bytes(&mut raw)?;
    Ok(encode_base64_url(&raw))
}

#[cfg(windows)]
fn fill_random_bytes(buf: &mut [u8]) -> Result<()> {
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
    // SAFETY: `buf` is valid for `buf.len()` writable bytes and `h_algorithm` is null with system RNG flag.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        anyhow::bail!("BCryptGenRandom falló con código {status}");
    }
    Ok(())
}

#[cfg(not(windows))]
fn fill_random_bytes(buf: &mut [u8]) -> Result<()> {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom")?;
    f.read_exact(buf)?;
    Ok(())
}

pub fn is_https_request(headers: &HeaderMap) -> bool {
    if headers.contains_key("tailscale-user-login") {
        return true;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("https"))
}

pub fn is_mobile_ua(headers: &HeaderMap) -> bool {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ua| {
            let low = ua.to_ascii_lowercase();
            low.contains("iphone")
                || low.contains("ipad")
                || low.contains("android")
                || low.contains("mobile")
        })
}

fn sanitize_next_path(next: Option<&str>, headers: &HeaderMap) -> String {
    if let Some(raw) = next {
        let trimmed = raw.trim();
        if trimmed.starts_with('/') && !trimmed.starts_with("//") && !trimmed.contains('\r') && !trimmed.contains('\n') {
            return trimmed.to_string();
        }
    }
    if is_mobile_ua(headers) {
        "/m".to_string()
    } else {
        "/".to_string()
    }
}

pub async fn require_auth(
    State(auth): State<PanelAuth>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    if path == "/login" || path == "/auth/login" || path == "/auth/logout" {
        return next.run(req).await;
    }
    if auth.is_authorized(req.headers()) {
        return next.run(req).await;
    }
    if path.starts_with("/api/") {
        return (
            StatusCode::UNAUTHORIZED,
            [
                (header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Bearer realm="Arista Bot""#)),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
            Json(json!({
                "ok": false,
                "error": "No autorizado. Inicia sesión con la clave del panel."
            })),
        )
            .into_response();
    }
    let next_target = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .filter(|s| s.starts_with('/') && !s.starts_with("//"))
        .unwrap_or("/");
    let html = render_login_html(next_target, None);
    (
        StatusCode::UNAUTHORIZED,
        [(header::CACHE_CONTROL, "no-store")],
        Html(html),
    )
        .into_response()
}

#[derive(Deserialize, Default)]
pub struct LoginQuery {
    pub next: Option<String>,
}

pub async fn login_page_handler(
    State(auth): State<PanelAuth>,
    headers: HeaderMap,
    Query(q): Query<LoginQuery>,
) -> Response {
    let target = sanitize_next_path(q.next.as_deref(), &headers);
    if auth.is_authorized(&headers) {
        return Redirect::to(&target).into_response();
    }
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Html(render_login_html(&target, None)),
    )
        .into_response()
}

pub async fn login_submit_handler(
    State(auth): State<PanelAuth>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("application/json"))
        || headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.contains("application/json"));

    let (token, next_raw) = parse_login_payload(&headers, &body);
    let target = sanitize_next_path(next_raw.as_deref(), &headers);

    if !auth.check_rate_limit().await {
        if wants_json {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "ok": false, "error": "Demasiados intentos. Espera un minuto." })),
            )
                .into_response();
        }
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::CACHE_CONTROL, "no-store")],
            Html(render_login_html(
                &target,
                Some("Demasiados intentos fallidos. Espera un minuto e inténtalo de nuevo."),
            )),
        )
            .into_response();
    }

    if !auth.verify_token(&token) {
        auth.record_failure().await;
        if wants_json {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "ok": false, "error": "Clave incorrecta." })),
            )
                .into_response();
        }
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Html(render_login_html(&target, Some("Clave incorrecta. Revisa el fichero local de credenciales."))),
        )
            .into_response();
    }

    let cookie = auth.build_session_cookie(is_https_request(&headers));
    let mut resp = if wants_json {
        (StatusCode::OK, Json(json!({ "ok": true, "next": target }))).into_response()
    } else {
        Redirect::to(&target).into_response()
    };
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub async fn logout_handler(headers: HeaderMap) -> Response {
    let cookie = PanelAuth::build_clear_cookie(is_https_request(&headers));
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("application/json"));
    let mut resp = if wants_json {
        (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
    } else {
        Redirect::to("/login").into_response()
    };
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Deserialize)]
struct JsonLogin {
    token: Option<String>,
    password: Option<String>,
    next: Option<String>,
}

fn parse_login_payload(headers: &HeaderMap, body: &[u8]) -> (String, Option<String>) {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.contains("application/json"));
    if is_json {
        if let Ok(parsed) = serde_json::from_slice::<JsonLogin>(body) {
            let tok = parsed.token.or(parsed.password).unwrap_or_default();
            return (tok, parsed.next);
        }
    }
    let text = String::from_utf8_lossy(body);
    let mut token = String::new();
    let mut next = None;
    for pair in text.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let key = url_decode(k);
            let val = url_decode(v);
            if key == "token" || key == "password" {
                token = val;
            } else if key == "next" {
                next = Some(val);
            }
        }
    }
    (token, next)
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push(((h << 4) | l) as u8);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render_login_html(next: &str, error: Option<&str>) -> String {
    let err_block = match error {
        Some(msg) => format!(r#"<div class="err" role="alert">{}</div>"#, esc_html(msg)),
        None => String::new(),
    };
    let next_esc = esc_html(next);
    format!(
        r##"<!DOCTYPE html>
<html lang="es">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="theme-color" content="#12161c">
<title>Arista Bot · Acceso</title>
<style>
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
    padding: 20px; background: #12161c; color: #e4eaf2;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }}
  .card {{
    width: 100%; max-width: 390px; background: #1a2029; border: 1px solid #2b3442;
    border-radius: 16px; padding: 24px 20px; box-shadow: 0 12px 32px rgba(0,0,0,0.35);
  }}
  .brand {{ display: flex; align-items: center; gap: 12px; margin-bottom: 18px; }}
  .logo {{
    width: 40px; height: 40px; border-radius: 11px; display: grid; place-items: center;
    background: #2f5c9e; color: #f1f5fb; font-weight: 700; font-size: 18px;
  }}
  h1 {{ margin: 0; font-size: 19px; font-weight: 600; }}
  .sub {{ margin: 2px 0 0; font-size: 13px; color: #95a3b6; }}
  label {{ display: block; font-size: 13px; color: #b7c3d4; margin-bottom: 8px; }}
  input[type=password] {{
    width: 100%; height: 48px; padding: 0 14px; border-radius: 10px;
    border: 1px solid #354154; background: #11161d; color: #eef3f8;
    font-size: 16px; outline: none;
  }}
  input[type=password]:focus {{ border-color: #5b8fd9; }}
  button {{
    margin-top: 14px; width: 100%; height: 48px; border: 0; border-radius: 10px;
    background: #366bb8; color: #f6f9fc; font-size: 16px; font-weight: 600; cursor: pointer;
  }}
  button:active {{ transform: scale(0.99); }}
  .err {{
    margin-bottom: 14px; padding: 10px 12px; border-radius: 10px;
    background: rgba(214, 96, 106, 0.14); border: 1px solid rgba(214, 96, 106, 0.4);
    color: #f2a7ae; font-size: 13px; line-height: 1.4;
  }}
  .hint {{ margin-top: 14px; font-size: 12px; color: #8c9aad; line-height: 1.45; }}
</style>
</head>
<body>
  <main class="card">
    <div class="brand">
      <div class="logo">A</div>
      <div>
        <h1>Arista Bot</h1>
        <p class="sub">Acceso protegido al panel de control</p>
      </div>
    </div>
    {err_block}
    <form method="post" action="/auth/login" autocomplete="on">
      <input type="hidden" name="next" value="{next_esc}">
      <label for="token">Clave de acceso</label>
      <input id="token" name="token" type="password" autocomplete="current-password" required autofocus placeholder="Introduce la clave local">
      <button type="submit">Entrar</button>
    </form>
    <p class="hint">La clave se guarda localmente en el PC del bot. Tu navegador la mantendrá recordada en una cookie segura.</p>
  </main>
</body>
</html>"##
    )
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn derive_session_cookie(token: &str) -> String {
    let mut input = Vec::with_capacity(SESSION_DOMAIN_SEP.len() + token.len());
    input.extend_from_slice(SESSION_DOMAIN_SEP);
    input.extend_from_slice(token.as_bytes());
    let digest = sha256(&input);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    hex
}

fn encode_base64_url(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TBL[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TBL[(n & 63) as usize] as char);
        }
    }
    out
}

fn decode_base64_str(s: &str) -> Option<String> {
    let mut vals = Vec::with_capacity(s.len());
    for b in s.bytes() {
        if b == b'=' {
            break;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    let mut i = 0;
    while i + 1 < vals.len() {
        let v0 = vals[i] as u32;
        let v1 = vals[i + 1] as u32;
        out.push(((v0 << 2) | (v1 >> 4)) as u8);
        if i + 2 < vals.len() {
            let v2 = vals[i + 2] as u32;
            out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            if i + 3 < vals.len() {
                let v3 = vals[i + 3] as u32;
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            }
        }
        i += 4;
    }
    String::from_utf8(out).ok()
}

/// Pure-Rust FIPS 180-4 SHA-256 (avoids adding external crates offline).
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_standard_vector() {
        let digest = sha256(b"abc");
        let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn generates_and_verifies_token_headers() {
        let tok = generate_token().unwrap();
        assert_eq!(tok.len(), 32);
        let auth = PanelAuth::from_token(tok.clone(), PathBuf::from("test-token.txt"));

        let mut hdrs = HeaderMap::new();
        assert!(!auth.is_authorized(&hdrs));

        hdrs.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {tok}")).unwrap(),
        );
        assert!(auth.is_authorized(&hdrs));

        let mut bad = HeaderMap::new();
        bad.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer wrong-token"),
        );
        assert!(!auth.is_authorized(&bad));

        let mut cookie_hdr = HeaderMap::new();
        cookie_hdr.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("{COOKIE_NAME}={}", auth.inner.session_cookie)).unwrap(),
        );
        assert!(auth.is_authorized(&cookie_hdr));
    }
}
