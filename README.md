# Arista Bot — Multi-Account Automation for Evony: The King's Return

**Arista Bot** is a local multi-account automation platform for **Evony: The King's Return** on **Windows + BlueStacks 5**, powered by a native **Rust (Tokio + ADB TCP)** engine, a parallel **DirectML GPU-accelerated RapidOCR** worker pool, and a local **Ant Design 5 dark-mode web dashboard** (`http://127.0.0.1:8800`) with built-in **English / Spanish i18n**.

> **Safe by design:** Gem-safe (never taps Buy or spends gems without an explicit shield cap), disconnect-safe (pauses immediately on disconnect and never taps Quit), **SvS Protection** (automatically blocks gathering outside your bubble), and humanized anti-ban taps.  
> *Disclaimer: Automating Evony may violate its Terms of Service. Use at your own risk.*

---

## Screenshots

### Overview & General Settings
![Arista Bot Overview](docs/screenshots/overview.png)

### Rally Management — Multi-Account Auto-Join & Farm Templates
![Arista Bot Rally Management](docs/screenshots/rallies.png)

### Auto-Shield, Gathering, Stamina, Dailies & T1 Training
![Arista Bot Shields, Farm & T1](docs/screenshots/defense.png)

---

## Highlights & New Features

> Full feature breakdown, role presets, and dashboard reference in **[FEATURES.md](./FEATURES.md)**.

- **Native Rust Engine (`murderbot-adb` + `murderbot-core` + `murderbot-web`):**
  - Direct **ADB TCP wire protocol** (`127.0.0.1:5037`) — zero `adb.exe` subprocess spawning per screenshot or tap.
  - Auto-discovery of **BlueStacks 5** instances from `bluestacks.conf`, running **9+ concurrent accounts** at **`540×960`** (dynamic scaling from `1080×1920`).
  - Portable binary (`murderbot-rust.exe`) with automatic discovery of `ocr_daemon.py` and `.venv-win`, packaged via GitHub Actions Windows ZIP releases.
- **Ultra-Low-Latency GPU OCR (`ocr_daemon.py` + `ocr_worker.rs`):**
  - Parallel **3-process RapidOCR pool** over a zero-disk binary RGBA pipe (no temp files, no JPEG roundtrip).
  - **DirectML GPU acceleration** (`onnxruntime-directml`, cutting inference from **386 ms → 72 ms** per frame) + `blake2b` LRU cache (<0.3 ms on unchanged frames) + 30 s `pidof` cache.
  - **Stitched HUD Strip (`OCR2`)** (top 42% + bottom 26%) for status/shield probes and **cropped ROI (`OCR1`)** for hot paths.
  - **Bilingual EN / ES game OCR** tolerant to accents and spaceless text (`AllianceWar`, `TruceAgreement`, `RallyMonthlyCard`) + **17+ bosses** with bilingual aliases.
- **Safety & Anti-Ban:**
  - **Humanized taps (`human_tap`):** center-biased ±6 px jitter, variable press duration (45–135 ms), and natural randomized pauses.
  - **Auto-Join & Rally Monthly Card guard:** strictly ignores the bottom *Auto-Join* bar, verifies *March Setup* via OCR before tapping Preset/March, and safely dismisses popups via a 3-tier cascade (*Back → top-right X → modal X*).
  - **Gem-safe**, **Disconnect-safe**, **SvS Guard**, and **DRY-RUN by default**.
- **6 One-Click Role Profiles & 13 Automated Tasks:**
  - Roles: **Main**, **Rally Setter**, **Rally Farm**, **Gatherer**, **T1 Trainer**, and **Custom**.
  - Tasks: **Auto-Join Rallies** (with one-click Farm template sync), **Boss Hunt & Rally Setter** (*Create Rally* / *Solo*, alliance hive radius, stamina reserve), **Auto-Shield**, **Auto-Stamina**, **Resource Gathering**, **Alliance Help**, **Daily Rewards**, **Inventory Chests**, **Gold Levy**, **Beauty**, **Wheel**, **T1 Training**, and **Black Market**.
- **7-Page Web Control Center (`http://127.0.0.1:8800`):**
  - Dark **Ant Design 5** UI with **EN / ES language switcher**, Preset `I`–`VIII` dropdowns, toggle switches, quick task pills, live KPIs, visual `540×960` template cropper, and filterable real-time logs.

---

## Architecture

```text
Browser (http://127.0.0.1:8800)  [EN / ES i18n]
        │  REST + JPEG stream
        ▼
murderbot-web (Axum + embedded Ant Design 5 ui.html)
        │
        ▼
murderbot-core (Tokio · engine · tasks · i18n · scale_ui · models)
   ├──► murderbot-adb (Native ADB TCP :5037)  ──► BlueStacks 5 (540×960)
   └──► ocr_worker (3× zero-disk RGBA pipes)  ──► ocr_daemon.py (RapidOCR + DirectML GPU)
```

---

## Installation Roadmap (Windows + BlueStacks 5)

### Quick Option — Download Compiled Release (No Rust Required)
1. Download `arista-bot-vX.Y.Z-windows-x64.zip` from **[Releases](https://github.com/tarenas65/arista-bot/releases)** and extract it anywhere (e.g. `C:\AristaBot\`).
2. Ensure **Python 3.12+** and **BlueStacks 5** (with ADB enabled and instances set to `540×960`) are installed.
3. Run **`setup-ocr.bat`** once to create `.venv-win` with RapidOCR + DirectML GPU.
4. Launch **`start-dry-run.bat`** (safe simulation) or **`start-live.bat`** (live mode). The dashboard opens at `http://127.0.0.1:8800`.

### Full Option — Build From Source (6 Phases)

#### Phase 1 · Base Tools
- **Git for Windows:** [git-scm.com](https://git-scm.com/download/win)
- **Python 3.12+:** [python.org](https://www.python.org/downloads/) (check *"Add python.exe to PATH"*).
- **Rust (`rustup` + `cargo`):** [rustup.rs](https://rustup.rs/) (requires *Visual Studio Build Tools* with C++ workload).
- **BlueStacks 5:** [bluestacks.com](https://www.bluestacks.com/) (Pie 64-bit instances).

#### Phase 2 · Configure BlueStacks 5 & ADB
1. In **BlueStacks → Settings → Advanced**, enable **Android Debug Bridge (ADB)**.
2. Set every instance to **Portrait `540×960`** (160 DPI) for minimal CPU/RAM usage across 9+ accounts; all bot coordinates scale automatically from `1080×1920`.
3. Install **Evony: The King's Return** (Google Play, package `com.topgamesinc.evony`) and sign in.

#### Phase 3 · Clone & Setup GPU OCR Worker
```powershell
git clone https://github.com/tarenas65/arista-bot.git
cd arista-bot

# Create Python venv and install RapidOCR + DirectML GPU
python -m venv .venv-win
.\.venv-win\Scripts\pip.exe install -r requirements-windows.txt

# Verify DirectML GPU provider (should include 'DmlExecutionProvider')
.\.venv-win\Scripts\python.exe -c "import onnxruntime as ort; print(ort.get_available_providers())"
```

#### Phase 4 · Test & Build the Rust Engine
```powershell
# Run unit tests (EN/ES i18n, 540x960 scaling, Auto-Join / Monthly Card guards)
cargo test --manifest-path rust\Cargo.toml

# Build optimized release binary
cargo build --release --manifest-path rust\Cargo.toml
```

#### Phase 5 · First Safe Launch (`DRY-RUN`)
1. Start the control center in read-only simulation mode:
   ```powershell
   .\rust\target\release\murderbot-rust.exe
   ```
2. Open **`http://127.0.0.1:8800`** in your browser.
3. Click **Detect instances** to import active ports from `bluestacks.conf`.
4. Assign a **Role Profile** (`Main`, `Rally Setter`, `Rally Farm`, `Gatherer`, `T1 Trainer`) and configure Presets (`I`–`VIII`), shields, and **SvS Mode**.
5. Verify in **Overview** and **Live Logs** that OCR accurately detects screens (`city`, `world_map`, `alliance_war`) and shield timers.

#### Phase 6 · Go Live (`LIVE`)
1. Test **1 single farm account** first in live mode:
   ```powershell
   # Live mode (start accounts individually from the dashboard)
   .\rust\target\release\murderbot-rust.exe --live

   # Live mode starting all configured accounts automatically
   .\rust\target\release\murderbot-rust.exe --live --start-all
   ```
2. Confirm 2–3 clean cycles in the live log (rally join, *March Setup* check, popup dismissal).
3. Once verified, start the remaining accounts with **Start all**.

---

## Documentation

- **[FEATURES.md](./FEATURES.md)** — Complete catalog of features, performance optimizations (ADB TCP, DirectML GPU, HUD Strip), anti-ban guards, 6 role profiles, 13 tasks, and 7 dashboard pages.
- **[DEVELOPMENT.md](./DEVELOPMENT.md)** — Internal architecture, Git workflow, safety invariants, OCR tuning guide, coordinate scaling, 6-step checklist for adding new tasks, and the **Evony Patch Playbook**.

---

## Repository Structure

| Path | Description |
|---|---|
| `rust/crates/murderbot-adb/` | Native ADB TCP client and BlueStacks 5 instance discovery |
| `rust/crates/murderbot-core/` | Tokio engine, scheduler, 13 tasks, EN/ES i18n, UI scaling, and OCR pool |
| `rust/crates/murderbot-web/` | Axum HTTP server and embedded bilingual SPA dashboard (`ui.html`) |
| `ocr_daemon.py` | Binary-piped RapidOCR worker with DirectML GPU acceleration and LRU cache |
| `release/` | Portable Windows setup (`setup-ocr.bat`) and launcher scripts for ZIP releases |
| `.github/workflows/release.yml` | CI/CD workflow for building and publishing Windows x64 ZIP releases |
| `docs/screenshots/` | Sanitized UI screenshots (zero connected accounts) |
| `FEATURES.md` | Complete feature and optimization catalog |
| `DEVELOPMENT.md` | Developer guide, task extension checklist, and Evony Patch Playbook |

---

*Originally forked from `vipulnsward/murder-bot` and rebuilt for multi-account Windows automation on a native Rust + DirectML OCR architecture.*
