//! Zero-disk, binary-piped persistent RapidOCR worker bridge for Rust.
//!
//! Streams raw RGBA pixels directly from ADB TCP `RawFrame` into `ocr_daemon.py`
//! over stdin (0 disk writes, 0 JPEG encode/decode), with optional ROI crop `[x1, y1, x2, y2]`
//! and automatic frame-hash caching.

use crate::i18n::OcrToken;
use anyhow::{anyhow, Context, Result};
use murderbot_adb::RawFrame;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

const MAGIC: u32 = 0x4F43_5231; // "OCR1"

struct WorkerProc {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[derive(Clone)]
pub struct OcrWorker {
    python_bin: PathBuf,
    script_path: PathBuf,
    inner: Arc<Mutex<Option<WorkerProc>>>,
}

impl OcrWorker {
    pub fn new(python_bin: PathBuf, script_path: PathBuf, _temp_dir: PathBuf) -> Self {
        Self {
            python_bin,
            script_path,
            inner: Arc::new(Mutex::new(None)),
        }
    }

    async fn ensure_started(&self, guard: &mut Option<WorkerProc>) -> Result<()> {
        if guard.is_some() {
            return Ok(());
        }
        let mut cmd = Command::new(&self.python_bin);
        cmd.arg(&self.script_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().with_context(|| {
            format!("failed to spawn OCR worker {:?}", self.script_path)
        })?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let mut reader = BufReader::new(stdout);
        let mut ready_line = String::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            reader.read_line(&mut ready_line),
        )
        .await
        .context("OCR worker startup timeout")??;
        *guard = Some(WorkerProc {
            _child: child,
            stdin,
            stdout: reader,
        });
        Ok(())
    }

    /// Run RapidOCR directly on an in-memory `RawFrame` (zero disk I/O, zero JPEG).
    /// Pass `box_xy = Some([x1, y1, x2, y2])` for 3-5x faster cropped ROI OCR.
    pub async fn read_raw(&self, frame: &RawFrame, box_xy: Option<[i32; 4]>) -> Result<Vec<OcrToken>> {
        let mut guard = self.inner.lock().await;
        self.ensure_started(&mut guard).await?;
        let proc = guard.as_mut().unwrap();

        let [x1, y1, x2, y2] = box_xy.unwrap_or([0, 0, 0, 0]);
        let mut hdr = [0u8; 28];
        hdr[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        hdr[4..8].copy_from_slice(&frame.width.to_le_bytes());
        hdr[8..12].copy_from_slice(&frame.height.to_le_bytes());
        hdr[12..16].copy_from_slice(&x1.to_le_bytes());
        hdr[16..20].copy_from_slice(&y1.to_le_bytes());
        hdr[20..24].copy_from_slice(&x2.to_le_bytes());
        hdr[24..28].copy_from_slice(&y2.to_le_bytes());

        if let Err(e) = proc.stdin.write_all(&hdr).await {
            *guard = None;
            return Err(e.into());
        }
        if let Err(e) = proc.stdin.write_all(&frame.rgba).await {
            *guard = None;
            return Err(e.into());
        }
        proc.stdin.flush().await?;

        let mut resp = String::new();
        let n = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            proc.stdout.read_line(&mut resp),
        )
        .await
        .context("OCR read timeout")??;
        if n == 0 {
            *guard = None;
            return Err(anyhow!("OCR worker exited unexpectedly"));
        }

        let val: Value = serde_json::from_str(&resp)?;
        let mut out = Vec::new();
        if let Some(arr) = val.get("tokens").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(pair) = item.as_array() else { continue };
                if pair.len() < 3 {
                    continue;
                }
                let text = pair[0].as_str().unwrap_or("").to_string();
                let coords = pair[1].as_array();
                let x = coords.and_then(|c| c.first()).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let y = coords.and_then(|c| c.get(1)).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let conf = pair[2].as_f64().unwrap_or(0.0) as f32;
                out.push(OcrToken { text, x, y, conf });
            }
        }
        Ok(out)
    }
}
