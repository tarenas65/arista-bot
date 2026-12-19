//! Persistent single-process RapidOCR worker bridge for Rust.
//!
//! Spawns `ocr_daemon.py` once (loaded with `intra_op_num_threads=2, inter_op_num_threads=1`)
//! and communicates via JSON lines over stdin/stdout, protected by an async Mutex so
//! multiple Tokio account tasks never cause ONNX thread oversubscription.

use crate::i18n::OcrToken;
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

struct WorkerProc {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[derive(Clone)]
pub struct OcrWorker {
    python_bin: PathBuf,
    script_path: PathBuf,
    temp_dir: PathBuf,
    inner: Arc<Mutex<Option<WorkerProc>>>,
}

impl OcrWorker {
    pub fn new(python_bin: PathBuf, script_path: PathBuf, temp_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&temp_dir);
        Self {
            python_bin,
            script_path,
            temp_dir,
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

    /// Run RapidOCR on a JPEG byte slice (optionally cropped to `[x1, y1, x2, y2]`).
    pub async fn read_jpeg(&self, key: &str, jpeg: &[u8], box_xy: Option<[i32; 4]>) -> Result<Vec<OcrToken>> {
        let img_path = self.temp_dir.join(format!("ocr_{}.jpg", key));
        tokio::fs::write(&img_path, jpeg).await?;
        self.read_path(&img_path, box_xy).await
    }

    pub async fn read_path(&self, path: &Path, box_xy: Option<[i32; 4]>) -> Result<Vec<OcrToken>> {
        let mut guard = self.inner.lock().await;
        self.ensure_started(&mut guard).await?;
        let proc = guard.as_mut().unwrap();

        let req = json!({
            "path": path.to_string_lossy(),
            "box": box_xy,
        });
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');
        if let Err(e) = proc.stdin.write_all(line.as_bytes()).await {
            *guard = None;
            return Err(e.into());
        }
        proc.stdin.flush().await?;

        let mut resp = String::new();
        let n = tokio::time::timeout(
            std::time::Duration::from_secs(15),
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
