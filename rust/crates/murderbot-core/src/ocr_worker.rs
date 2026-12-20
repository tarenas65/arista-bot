//! Parallel 3-process binary-piped RapidOCR worker pool for Arista Bot.
//!
//! Runs 3 independent persistent `ocr_daemon.py` processes in parallel (zero Python GIL
//! contention, zero single-Mutex queue bottleneck, zero disk I/O), with:
//!   - `read_hud(&frame)` -> fast stitched top+bottom status/shield scan (~150ms)
//!   - `read_raw(&frame, box_xy)` -> explicit ROI or full-frame scan

use crate::i18n::OcrToken;
use anyhow::{anyhow, Context, Result};
use murderbot_adb::RawFrame;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

const MAGIC_FULL: u32 = 0x4F43_5231; // "OCR1"
const MAGIC_HUD: u32 = 0x4F43_5232;  // "OCR2"
const POOL_SIZE: usize = 3;

struct WorkerProc {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[derive(Clone)]
pub struct OcrWorker {
    python_bin: PathBuf,
    script_path: PathBuf,
    slots: Arc<Vec<Mutex<Option<WorkerProc>>>>,
    rr: Arc<AtomicUsize>,
}

impl OcrWorker {
    pub fn new(python_bin: PathBuf, script_path: PathBuf, _temp_dir: PathBuf) -> Self {
        let mut slots = Vec::with_capacity(POOL_SIZE);
        for _ in 0..POOL_SIZE {
            slots.push(Mutex::new(None));
        }
        Self {
            python_bin,
            script_path,
            slots: Arc::new(slots),
            rr: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Pre-warm all 3 OCR processes in parallel at startup; returns any startup error messages.
    pub async fn warmup_all(&self) -> Vec<String> {
        let mut futs = Vec::new();
        for idx in 0..self.slots.len() {
            let me = self.clone();
            futs.push(tokio::spawn(async move {
                let mut g = me.slots[idx].lock().await;
                me.ensure_started(&mut g).await.err().map(|e| format!("worker #{}: {}", idx + 1, e))
            }));
        }
        let mut errs = Vec::new();
        for f in futs {
            if let Ok(Some(msg)) = f.await {
                errs.push(msg);
            }
        }
        errs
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

    /// Fast stitched top+bottom HUD/shield/status OCR (~2x faster than full frame).
    pub async fn read_hud(&self, frame: &RawFrame) -> Result<Vec<OcrToken>> {
        self.send_frame(MAGIC_HUD, frame, [0, 0, 0, 0]).await
    }

    /// Full-frame or cropped `[x1, y1, x2, y2]` OCR directly on an in-memory `RawFrame`.
    pub async fn read_raw(&self, frame: &RawFrame, box_xy: Option<[i32; 4]>) -> Result<Vec<OcrToken>> {
        self.send_frame(MAGIC_FULL, frame, box_xy.unwrap_or([0, 0, 0, 0])).await
    }

    async fn send_frame(&self, magic: u32, frame: &RawFrame, box_xy: [i32; 4]) -> Result<Vec<OcrToken>> {
        // Pick the first free slot without blocking if possible, else round-robin
        let slot_idx = {
            let mut picked = None;
            for i in 0..self.slots.len() {
                if self.slots[i].try_lock().is_ok() {
                    picked = Some(i);
                    break;
                }
            }
            picked.unwrap_or_else(|| self.rr.fetch_add(1, Ordering::Relaxed) % self.slots.len())
        };

        let mut guard = self.slots[slot_idx].lock().await;
        self.ensure_started(&mut guard).await?;
        let proc = guard.as_mut().unwrap();

        let [x1, y1, x2, y2] = box_xy;
        let mut hdr = [0u8; 28];
        hdr[0..4].copy_from_slice(&magic.to_le_bytes());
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
