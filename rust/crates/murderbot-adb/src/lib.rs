//! Native async Rust ADB TCP protocol client + BlueStacks 5 instance discovery.
//!
//! Talks directly to the local ADB server over TCP (`127.0.0.1:5037`) using the
//! official ADB wire protocol (`<4-hex-len><payload>`), eliminating `HD-Adb.exe`
//! subprocess spawning for every screenshot, tap, swipe, and shell command.

use anyhow::{anyhow, bail, Context, Result};
use image::{ImageBuffer, Rgba};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Cursor;
use std::net::{SocketAddr, TcpStream as StdTcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const DEFAULT_ADB_HOST: &str = "127.0.0.1:5037";
pub const DEFAULT_BLUESTACKS_CONF: &str = r"C:\ProgramData\BlueStacks_nxt\bluestacks.conf";

const ADB_CANDIDATES: &[&str] = &[
    r"C:\Program Files\BlueStacks_nxt\HD-Adb.exe",
    r"C:\Program Files (x86)\BlueStacks_nxt\HD-Adb.exe",
    r"C:\platform-tools\adb.exe",
    r"C:\Android\platform-tools\adb.exe",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueStacksInstance {
    pub instance_id: String,
    pub display_name: String,
    pub adb_port: u16,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub online: bool,
}

impl BlueStacksInstance {
    pub fn device(&self) -> String {
        format!("127.0.0.1:{}", self.adb_port)
    }
}

/// Find the ADB binary path (only needed once to start the ADB daemon if port 5037 is down).
pub fn find_adb_bin() -> String {
    if let Ok(v) = std::env::var("EVONY_ADB_PATH") {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    for cand in ADB_CANDIDATES {
        if Path::new(cand).is_file() {
            return (*cand).to_string();
        }
    }
    "adb".to_string()
}

pub fn is_port_open(port: u16) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    StdTcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

pub fn parse_bluestacks_conf_text(text: &str) -> Vec<BlueStacksInstance> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"^bst\.instance\.([^.]+)\.([^=]+)="?(.*?)"?$"#).expect("valid regex")
    });

    let mut raw: HashMap<String, HashMap<String, String>> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(caps) = re.captures(line) {
            let inst_id = caps[1].to_string();
            let key = caps[2].to_string();
            let val = caps[3].to_string();
            raw.entry(inst_id).or_default().insert(key, val);
        }
    }

    let mut out = Vec::new();
    for (inst_id, kv) in raw {
        let port_s = kv
            .get("status.adb_port")
            .or_else(|| kv.get("adb_port"))
            .map(String::as_str)
            .unwrap_or("");
        let Ok(port) = port_s.parse::<u16>() else {
            continue;
        };
        let display_name = kv
            .get("display_name")
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| inst_id.clone());
        let width = kv.get("fb_width").and_then(|s| s.parse().ok()).unwrap_or(540);
        let height = kv.get("fb_height").and_then(|s| s.parse().ok()).unwrap_or(960);
        let dpi = kv.get("dpi").and_then(|s| s.parse().ok()).unwrap_or(160);
        out.push(BlueStacksInstance {
            instance_id: inst_id,
            display_name,
            adb_port: port,
            width,
            height,
            dpi,
            online: false,
        });
    }
    out.sort_by_key(|i| i.adb_port);
    out
}

pub fn discover_bluestacks(conf_path: Option<&Path>, check_online: bool) -> Vec<BlueStacksInstance> {
    let path = conf_path
        .map(PathBuf::from)
        .or_else(|| std::env::var("BLUESTACKS_CONF").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_BLUESTACKS_CONF));
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut insts = parse_bluestacks_conf_text(&text);
    if check_online {
        for inst in &mut insts {
            inst.online = is_port_open(inst.adb_port);
        }
    }
    insts
}

/// Ensure the local ADB server (127.0.0.1:5037) is running.
pub fn ensure_adb_server() {
    if is_port_open(5037) {
        return;
    }
    let bin = find_adb_bin();
    let mut cmd = Command::new(&bin);
    cmd.arg("start-server");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd.output();
}

#[derive(Debug, Clone)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl RawFrame {
    pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        let img = ImageBuffer::<Rgba<u8>, _>::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or_else(|| anyhow!("invalid RGBA buffer {}x{}", self.width, self.height))?;
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        let mut out = Cursor::new(Vec::new());
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        enc.encode_image(&rgb)?;
        Ok(out.into_inner())
    }

    pub fn crop_png(&self, x: u32, y: u32, w: u32, h: u32) -> Result<Vec<u8>> {
        let img = ImageBuffer::<Rgba<u8>, _>::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or_else(|| anyhow!("invalid RGBA buffer"))?;
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let w = w.min(self.width - x).max(1);
        let h = h.min(self.height - y).max(1);
        let cropped = image::imageops::crop_imm(&img, x, y, w, h).to_image();
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(cropped)
            .write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}

/// Native async ADB TCP client talking directly to `127.0.0.1:5037`.
#[derive(Debug, Clone)]
pub struct AdbClient {
    pub device: String,
    pub adb_host: String,
}

impl AdbClient {
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            device: device.into(),
            adb_host: DEFAULT_ADB_HOST.to_string(),
        }
    }

    async fn send_packet(stream: &mut TcpStream, payload: &str) -> Result<()> {
        let header = format!("{:04x}", payload.len());
        stream.write_all(header.as_bytes()).await?;
        stream.write_all(payload.as_bytes()).await?;
        let mut status = [0u8; 4];
        stream.read_exact(&mut status).await?;
        if &status == b"OKAY" {
            return Ok(());
        }
        if &status == b"FAIL" {
            let mut len_buf = [0u8; 4];
            stream.read_exact(&mut len_buf).await?;
            let len = usize::from_str_radix(std::str::from_utf8(&len_buf)?, 16)?;
            let mut msg = vec![0u8; len];
            stream.read_exact(&mut msg).await?;
            bail!("ADB FAIL: {}", String::from_utf8_lossy(&msg));
        }
        bail!("Unexpected ADB status: {:?}", String::from_utf8_lossy(&status));
    }

    async fn open_stream(&self) -> Result<TcpStream> {
        let stream = tokio::time::timeout(
            Duration::from_secs(5),
            TcpStream::connect(&self.adb_host),
        )
        .await
        .context("ADB daemon connect timeout")??;
        let _ = stream.set_nodelay(true);
        Ok(stream)
    }

    /// Connect the ADB server to this TCP device (`host:connect:127.0.0.1:5555`).
    pub async fn connect_device(&self) -> Result<String> {
        ensure_adb_server();
        let mut stream = self.open_stream().await?;
        Self::send_packet(&mut stream, &format!("host:connect:{}", self.device)).await?;
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).await?;
        let len = usize::from_str_radix(std::str::from_utf8(&len_buf)?, 16)?;
        let mut msg = vec![0u8; len];
        stream.read_exact(&mut msg).await?;
        Ok(String::from_utf8_lossy(&msg).to_string())
    }

    async fn transport(&self) -> Result<TcpStream> {
        let mut stream = self.open_stream().await?;
        let cmd = format!("host:transport:{}", self.device);
        if Self::send_packet(&mut stream, &cmd).await.is_err() {
            // Auto-connect once and retry transport
            let _ = self.connect_device().await;
            stream = self.open_stream().await?;
            Self::send_packet(&mut stream, &cmd).await?;
        }
        Ok(stream)
    }

    pub async fn shell(&self, cmd: &str) -> Result<String> {
        let mut stream = self.transport().await?;
        Self::send_packet(&mut stream, &format!("shell:{}", cmd)).await?;
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(8), stream.read_to_end(&mut buf))
            .await
            .context("ADB shell timeout")??;
        Ok(String::from_utf8_lossy(&buf).trim().to_string())
    }

    pub async fn exec_raw(&self, cmd: &str) -> Result<Vec<u8>> {
        let mut stream = self.transport().await?;
        Self::send_packet(&mut stream, &format!("exec:{}", cmd)).await?;
        let mut buf = Vec::with_capacity(540 * 960 * 4 + 32);
        tokio::time::timeout(Duration::from_secs(8), stream.read_to_end(&mut buf))
            .await
            .context("ADB exec timeout")??;
        Ok(buf)
    }

    pub async fn tap(&self, x: i32, y: i32) -> Result<()> {
        let _ = self.shell(&format!("input tap {} {}", x, y)).await?;
        Ok(())
    }

    pub async fn swipe(&self, x0: i32, y0: i32, x1: i32, y1: i32, dur_ms: u32) -> Result<()> {
        let _ = self
            .shell(&format!("input swipe {} {} {} {} {}", x0, y0, x1, y1, dur_ms))
            .await?;
        Ok(())
    }

    pub async fn back(&self) -> Result<()> {
        let _ = self.shell("input keyevent 4").await?;
        Ok(())
    }

    pub async fn pidof(&self, pkg: &str) -> Result<bool> {
        let out = self.shell(&format!("pidof {}", pkg)).await?;
        Ok(!out.trim().is_empty())
    }

    pub async fn screen_size(&self) -> Result<(u32, u32)> {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"(\d+)x(\d+)").unwrap());
        let out = self.shell("wm size").await?;
        let caps = re
            .captures(&out)
            .ok_or_else(|| anyhow!("could not parse wm size: {}", out))?;
        Ok((caps[1].parse()?, caps[2].parse()?))
    }

    /// Ultra-fast raw RGBA screencap directly over TCP (no PNG compression, no subprocess).
    pub async fn screencap_raw(&self) -> Result<RawFrame> {
        let raw = self.exec_raw("screencap").await?;
        if raw.len() < 16 {
            bail!("screencap payload too small ({} bytes)", raw.len());
        }
        let w = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let h = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let need = (w as usize) * (h as usize) * 4;
        if w == 0 || h == 0 || raw.len() < need {
            bail!("invalid screencap dimensions {}x{} (len={})", w, h, raw.len());
        }
        let rgba = raw[raw.len() - need..].to_vec();
        Ok(RawFrame {
            width: w,
            height: h,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bluestacks_conf() {
        let sample = r#"
bst.enable_adb_access="1"
bst.instance.Pie64.display_name="TOMAS R3"
bst.instance.Pie64.status.adb_port="5555"
bst.instance.Pie64.fb_width="540"
bst.instance.Pie64.fb_height="960"
bst.instance.Pie64.dpi="160"
bst.instance.Pie64_2.display_name="SANMAN CHEFI"
bst.instance.Pie64_2.status.adb_port="5575"
bst.instance.Pie64_2.fb_width="540"
bst.instance.Pie64_2.fb_height="960"
"#;
        let insts = parse_bluestacks_conf_text(sample);
        assert_eq!(insts.len(), 2);
        assert_eq!(insts[0].display_name, "TOMAS R3");
        assert_eq!(insts[0].device(), "127.0.0.1:5555");
        assert_eq!(insts[1].display_name, "SANMAN CHEFI");
        assert_eq!(insts[1].adb_port, 5575);
    }
}
