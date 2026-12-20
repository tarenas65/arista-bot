# Development & Maintenance Guide — Arista Bot (`murder-bot`)

This document explains **how to develop and maintain the project**: its architecture, how to improve OCR, handle UI/screen changes, add new automated tasks, and **the exact playbook to follow whenever Evony: The King's Return releases a game update**.

---

## 1. Current Architecture

Arista Bot runs on **Windows + BlueStacks 5 (multiple `540×960` instances)** using a high-throughput hybrid Rust + Python architecture:

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│  Browser  ──►  http://127.0.0.1:8800  (Ant Design 5 Dark SPA · EN/ES i18n)  │
└───────────────────────────────────▲──────────────────────────────────────────┘
                                    │ HTTP REST + JPEG stream
┌───────────────────────────────────┴──────────────────────────────────────────┐
│  rust/crates/murderbot-web  (Axum server + embedded ui.html)                 │
│  · Status, control, roles, tasks, live screenshots, visual template cropper │
└───────────────────────────────────▲──────────────────────────────────────────┘
                                    │
┌───────────────────────────────────┴──────────────────────────────────────────┐
│  rust/crates/murderbot-core (Async Tokio Engine)                             │
│  · engine.rs     -> multi-account loop, screen classifier, popups, rallies, │
│                     boss hunter, human_tap                                  │
│  · tasks.rs      -> 13 automated tasks (shield, stamina, gather, dailies…)  │
│  · i18n.rs       -> bilingual EN/ES OCR dictionary + boss aliases + regex   │
│  · scale_ui.rs   -> dynamic scaling from 1080×1920 reference coordinates    │
│  · models.rs     -> accounts_rust.json structs and RoleProfile presets      │
│  · ocr_worker.rs -> 3-process parallel Python OCR pool over binary pipes    │
└──────────────▲─────────────────────────────────────────▲─────────────────────┘
               │ ADB wire TCP (127.0.0.1:5037)           │ Stdin/Stdout RGBA
┌──────────────┴─────────────────────┐    ┌──────────────┴─────────────────────┐
│  rust/crates/murderbot-adb         │    │  ocr_daemon.py (.venv-win)         │
│  · Native ADB TCP wire client      │    │  · RapidOCR ONNX + DirectML GPU    │
│  · bluestacks.conf auto-discovery  │    │  · OCR1 (full/ROI) & OCR2 HUD mode │
│  · Raw RGBA capture, tap, swipe    │    │  · 64-entry blake2b LRU cache      │
└──────────────▲─────────────────────┘    └────────────────────────────────────┘
               │
        BlueStacks 5 (540×960, ports 5555..5655)
```

### Key File Map

| Path | Responsibility | Status |
|---|---|---|
| `rust/crates/murderbot-adb/src/lib.rs` | Native ADB TCP client (`127.0.0.1:5037`), raw RGBA screencap, `tap`, `swipe`, `back`, `pidof`, `bluestacks.conf` parser. | **Production** |
| `rust/crates/murderbot-core/src/engine.rs` | Global state, Tokio scheduler (up to 3 concurrent accounts), `probe_account`, `fast_ocr`, `dismiss_popup`, `run_rally_join`, `run_boss_hunt`, `human_tap`. | **Production** |
| `rust/crates/murderbot-core/src/tasks.rs` | Periodic task implementations (`run_shield_renew`, `run_stamina`, `run_gather`, `run_alliance_help`, `run_daily_rewards`, `run_open_chests`, `run_ocr_menu_task`). | **Production** |
| `rust/crates/murderbot-core/src/i18n.rs` | Bilingual EN/ES OCR tokens (`variants`), screen detectors (`is_city`, `is_worldmap`, `is_monthly_card`), `parse_join_buttons`, `ALL_BOSSES`, shield/coord parsers. | **Production** |
| `rust/crates/murderbot-core/src/scale_ui.rs` | Scales points and boxes from `1080×1920` reference to any live resolution (`540×960`, etc.). | **Production** |
| `rust/crates/murderbot-core/src/models.rs` | Data models persisted in `accounts_rust.json`, `RoleProfile` presets, and `AccountTasks` (13 tasks). | **Production** |
| `rust/crates/murderbot-core/src/ocr_worker.rs` | Pool of 3 parallel `ocr_daemon.py` workers communicating over zero-disk binary pipes. | **Production** |
| `rust/crates/murderbot-web/src/main.rs` | Axum HTTP server (`:8800`), `/api/*` routes, portable path resolution, template cropper (`/api/recortar`). | **Production** |
| `rust/crates/murderbot-web/src/ui.html` | Embedded SPA dashboard (**Arista Bot**, Ant Design 5 dark theme, EN/ES i18n) via `include_str!`. | **Production** |
| `ocr_daemon.py` | Python OCR worker (`.venv-win`) using RapidOCR + DirectML GPU (`DmlExecutionProvider`). | **Production** |
| `accounts_rust.json` | Live account configuration (gitignored; never commit personal accounts). | **Local Config** |
| `templates_custom/` | Custom PNG templates cropped via `/api/recortar` at native `540×960` (gitignored). | **Local Assets** |

---

## 2. Environment, Build Commands & Git Workflow

### 2.1 Environment & Portable Path Resolution
- **Python venv:** `.venv-win\Scripts\python.exe` (installed from `requirements-windows.txt`: `opencv-python`, `numpy`, `pillow`, `rapidocr-onnxruntime`, `onnxruntime-directml`).
- **Auto-discovery (`main.rs`):** `murderbot-rust.exe` automatically locates `ocr_daemon.py` (in the executable directory, parent directories, or current working directory) and `.venv-win\Scripts\python.exe`.
- **Optional environment overrides:**
  - `MURDERBOT_ROOT` — explicit root directory containing `ocr_daemon.py`.
  - `MURDERBOT_PYTHON` — explicit path to `python.exe`.
  - `MURDERBOT_PORT` — dashboard port (default `8800`).
  - `EVONY_ADB_PATH` — explicit path to `adb.exe` or `HD-Adb.exe`.

### 2.2 Common Commands (PowerShell)
```powershell
# 1) Run Rust unit tests (i18n, scale_ui, rally/popup guards)
cargo test --manifest-path rust\Cargo.toml

# 2) Build release binary (zero warnings expected)
cargo build --release --manifest-path rust\Cargo.toml

# 3) Start in safe DRY-RUN mode (read-only, no taps)
.\rust\target\release\murderbot-rust.exe

# 4) Start in LIVE mode
.\rust\target\release\murderbot-rust.exe --live

# 5) Start in LIVE mode and auto-start all configured accounts
.\rust\target\release\murderbot-rust.exe --live --start-all
```

> **Note on `ui.html`:** Because `ui.html` is embedded at compile time with `include_str!("ui.html")`, any dashboard edit requires rebuilding `murderbot-web` (`cargo build --release --manifest-path rust\Cargo.toml`).

### 2.3 Git & Release Workflow
- **Branches:** `main` is the production branch; use feature branches (e.g. `evony-con-v`) for development and merge into `main`.
- **Commit prefixes:** `feat(...)`, `fix(...)`, `perf(...)`, `ci(...)`, `docs(...)`.
- **Pre-commit check:** run `cargo test` and `cargo build --release`, and verify `git status` contains no personal files (`accounts_rust.json`, `.rust_tmp/`, `templates_custom/` are gitignored).
- **Publishing a Windows ZIP Release:** push a tag `vX.Y.Z` (e.g. `git tag v0.1.0 && git push origin v0.1.0`) or trigger **Actions → Release Windows ZIP → Run workflow**.

---

## 3. Non-Negotiable Safety Invariants

Every new feature or fix **must** uphold these 5 rules:

1. **Gem-Safe:**
   - Never tap `Buy`, `Purchase`, `Subscribe`, or price strings (`€`, `$`, `CHF`, `EUR`, `USD`).
   - The only permitted gem spend is `run_shield_renew` when `max_gemas` explicitly allows it.
   - **Never tap `MARCH_BTN_REF` blindly:** verify via OCR that *March Setup* opened (`is_march_setup`) before tapping Preset or March; otherwise tapping bottom-right hits *Auto-Join* and opens *Rally Monthly Card*.
2. **Disconnect-Safe:**
   - On any `disconnect` token (`disconnected`, `someone login`, `desconectado`, `otro dispositivo`), mark `desconectada = true` and pause immediately. Never auto-tap *Quit*.
3. **SvS Guard:**
   - When `config.svs == true`, `recolectar` is blocked in `run_one_cycle()`. Any future out-of-bubble march task must respect `cfg.svs`.
4. **Anti-Ban Humanization:**
   - Use `human_tap(cli, x, y, pause_lo_ms, pause_hi_ms)` (center-biased ±6 px jitter, 45–135 ms press duration, randomized pauses) instead of raw `cli.tap()` in repeated/critical flows.
5. **Staged Rollout:**
   - Validate in `DRY-RUN` → test `--live` on **1 single farm account** while watching `http://127.0.0.1:8800` → then enable the rest of the fleet.

---

## 4. Improving & Debugging OCR

### 4.1 How the OCR Pipeline Works
- `ocr_worker.rs` manages `POOL_SIZE = 3` persistent `ocr_daemon.py` workers.
- Binary stdin/stdout protocol (`HEADER_FMT = "<IIIiiii"`, 28-byte header + raw `w * h * 4` RGBA bytes):
  - **`MAGIC_HUD` (`0x4F435232`, "OCR2")** — called by `ocr.read_hud(&frame)` in `probe_account()`: stitches top 42% + bottom 26% and remaps `cy` back to full-frame coordinates.
  - **`MAGIC_FULL` (`0x4F435231`, "OCR1")** — called by `ocr.read_raw(&frame, box_xy)` in `fast_ocr()`: full frame (`None`) or explicit ROI (`Some(BOX_REF)`).
- `ocr_daemon.py` runs `RapidOCR` with `det_limit_side_len=320`, `rec_batch_num=16`, 64-entry `blake2b` LRU cache, and automatic DirectML GPU (`DmlExecutionProvider`).

### 4.2 Adding UI Tokens, Translations, or Bosses
1. Check `ocr_preview` in the dashboard to see the exact text RapidOCR emits. Remember that at `540×960`, RapidOCR frequently drops spaces (`AllianceWar`, `TruceAgreement`, `RallyMonthlyCard`).
2. Add lowercase, accent-free EN + ES variants in `rust/crates/murderbot-core/src/i18n.rs` (`variants()` for UI strings, `ALL_BOSSES` for event bosses).
3. Keep `i18n_ocr.py` (`TOKENS`, `BOSS_ALIASES`) synchronized.
4. Add a unit test under `#[cfg(test)] mod tests` in `i18n.rs` covering both positive matches (spaced + spaceless, EN + ES) and negative false positives (e.g. `Auto-Join` must not match `join`), then run `cargo test --manifest-path rust\Cargo.toml`.

### 4.3 Performance Tuning
- Always prefer `self.fast_ocr(cli, Some(BOX_REF))` over `probe_account()` inside hot loops.
- Tighter ROIs improve both speed and small-text accuracy under `det_limit_side_len=320`.
- If latency exceeds 250 ms, verify `DmlExecutionProvider` is active in `.venv-win`.

---

## 5. Managing Screens, Coordinates & Popups

### 5.1 Golden Rule: Always Define Coordinates at `1080×1920`
All `*_REF` constants in `engine.rs` and `tasks.rs` use the **`1080×1920`** reference frame and scale at runtime via `scale_ui`:
- `scale_ui::scale_pt(REF_PT, wh)`
- `scale_ui::scale_box(REF_BOX, wh)`
- `scale_ui::scale_x(x, wh.0)` / `scale_ui::scale_y(y, wh.1)`

If you measure coordinates on a `540×960` screenshot, **multiply by 2** before storing the `*_REF` constant.

### 5.2 Screen Classifier Priority (`engine.rs` → `probe_account`)
```text
1. disconnect      (highest priority — immediate safety pause)
2. monthly_card    (blocking purchase modal)
3. city_buff       (shield / city buff panel)
4. alliance_war    (active rallies screen)
5. city            (base city view)
6. world_map       (world map with X:Y coordinates)
7. alliance_menu   (alliance menu)
8. other           (fallback)
```
Always place modal/blocking screens **above** `city` and `world_map`.

### 5.3 Handling New Blocking Popups
1. Add EN/ES keywords to `sale_popup` or `monthly_card` in `i18n.rs`.
2. Verify `dismiss_popup()` closes it safely via its 3-tier cascade:
   - Tier 1: `cli.back().await`
   - Tier 2: `POPUP_TOP_X_REF` `(1016, 48)`
   - Tier 3: `MODAL_CLOSE_X_REF` `(955, 405)` and `BACK_ARROW_REF` `(80, 72)`
3. Never dismiss popups by tapping the bottom-center area.

### 5.4 Visual Templates (`templates_custom/`)
For icon-only UI elements without text, use the dashboard's **Templates (`540×960`)** tab (`POST /api/recortar`) to crop and save PNGs directly into `templates_custom/`.

---

## 6. Adding a New Activity / Task (6-Step Checklist)

1. **Data Model (`rust/crates/murderbot-core/src/models.rs`):**
   - Reuse `PeriodicTask` or define a new `Serialize`/`Deserialize` struct with `Default`.
   - Add the field to `AccountTasks` with **`#[serde(default)]`** so existing `accounts_rust.json` files deserialize cleanly.
   - Update `AccountConfig::apply_role_preset()` if the task belongs to a default role.
2. **OCR Tokens & Coordinates (`i18n.rs` + `tasks.rs`):**
   - Add EN/ES variants to `i18n.rs` (+ unit tests) and `1080×1920` `*_REF` constants to `tasks.rs`.
3. **Task Implementation (`rust/crates/murderbot-core/src/tasks.rs`):**
   - Implement `pub async fn run_<task>(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool` (or `u32`).
   - Start from a known state (`ensure_city` or `is_worldmap`), use `human_tap`, guard against purchase buttons, return cleanly via `BACK_ARROW_REF`, and log with `eng.log(...)`.
4. **Scheduler Wiring (`rust/crates/murderbot-core/src/engine.rs` → `run_one_cycle`):**
   - Place the task at the right priority tier (Shield → Rallies → Boss Hunt → Gather → Periodic) using `is_due(&st.last_task_ts, "<name>", interval_secs)`.
5. **API & Dashboard (`murderbot-web/src/main.rs` + `ui.html`):**
   - `/api/tareas/:id` already persists `AccountTasks` automatically.
   - Add controls and EN/ES i18n keys in `ui.html`.
6. **Build, Test & Staged Verification:**
   - Run `cargo test` and `cargo build --release`, verify in `DRY-RUN`, then test `--live` on 1 farm account before rolling out to all accounts.

---

## 7. Evony Patch Playbook (When the Game Updates)

Run this 15-minute checklist **before** leaving all accounts running unattended after any Evony patch:

1. **Pause the fleet:** click **Stop all** or launch in `DRY-RUN`. Update Evony in BlueStacks and open 1 test account manually so in-game assets finish downloading.
2. **Verify ADB & package:** click **Detect / Probe** on the test account. Confirm `online = true`, `evony_up = true`, and package `com.topgamesinc.evony`.
3. **Catch new startup/event popups:** inspect the screenshot and `ocr_preview` in the dashboard. Add any new popup keywords to `sale_popup` / `monthly_card` in `i18n.rs` and confirm `dismiss_popup()` closes them cleanly.
4. **Audit the 5 critical screens on 1 farm account:**
   - **City:** are `Alliance` and `Mail` still inside the bottom 26% (`MAGIC_HUD`)?
   - **Alliance War:** is the bottom *Auto-Join* bar still strictly below `y = 1640` (`RALLY_STRIP_REF` / `parse_join_buttons`)?
   - **March Setup:** are `PRESET_SLOTS_REF` (`y = 1700`) and `MARCH_BTN_REF` `(810, 1830)` still inside `MARCH_SETUP_BOX_REF`?
   - **Shield (`city_buff`):** does `extract_shield()` still parse the timer and locate *Truce Agreement*?
   - **Stamina (Monarch):** is `cur/cap` still within `y = 1320..1490` and `+` at `STAMINA_PLUS_REF`?
5. **Add new event bosses / translations:** update `ALL_BOSSES` and `variants()` in `i18n.rs` (and `i18n_ocr.py`) with unit tests.
6. **Verify & ship:** run `cargo test` + `cargo build --release`, test 2–3 live cycles on 1 farm, re-enable the fleet, and commit (`fix(evony-patch): ...`).

---

## 8. Quick Troubleshooting

| Symptom | Likely Cause | Fix |
|---|---|---|
| Bot taps *Auto-Join* and opens *Rally Monthly Card* | `RALLY_STRIP_REF` overlaps the bottom bar or `is_march_setup` false positive | Check `RALLY_STRIP_REF` (`y ≤ 1650`), `parse_join_buttons` (`max_y = 1640`), and `auto_join`/`monthly_card` tokens in `i18n.rs`. |
| Slow OCR (>300 ms/frame) | Running on CPU instead of DirectML GPU | Verify `DmlExecutionProvider` in `.venv-win` via `onnxruntime.get_available_providers()`. |
| Account shows offline while BlueStacks is running | ADB port changed in `bluestacks.conf` or ADB server `:5037` down | Click **Detect instances**; verify ADB is enabled in BlueStacks and check `EVONY_ADB_PATH`. |
| Screen not recognized after game update | Label changed or moved outside `MAGIC_HUD` top 42% / bottom 26% | Check `ocr_preview`; update `variants()` in `i18n.rs` or HUD bands in `ocr_daemon.py`. |
| Config resets after adding a field to `models.rs` | Missing `#[serde(default)]` breaks deserialization of existing `accounts_rust.json` | Add `#[serde(default)]` to the new field and rebuild. |
| Dashboard edits don't appear in browser | `ui.html` is compiled into the binary via `include_str!` | Rebuild `murderbot-web` (`cargo build --release`) and restart `murderbot-rust.exe`. |
