# Features & Highlights — Arista Bot

Comprehensive reference of **all features, performance optimizations, safety guards, and dashboard tools** built into **Arista Bot**.

---

## 1. Native Rust Engine & Performance Optimizations

Arista Bot replaces single-instance Python loops with a compiled **Rust (`Tokio` + `Axum`)** engine built to drive **9+ concurrent BlueStacks 5 instances** on Windows:

| Optimization | How It Works | Impact |
|---|---|---|
| **Native ADB TCP Client** (`murderbot-adb`) | Speaks the official binary ADB wire protocol directly to `127.0.0.1:5037` instead of spawning `adb.exe` / `HD-Adb.exe` subprocesses. | Eliminates Windows process-creation overhead on every screenshot, tap, and swipe. |
| **3-Process Parallel RapidOCR Pool** (`ocr_worker.rs`) | Maintains 3 persistent `ocr_daemon.py` workers with contention-free slot dispatch (zero Python GIL contention, zero single-mutex bottleneck). | Scans and drives up to 3 accounts concurrently without stalling. |
| **Zero-Disk Binary RGBA Pipe** | Streams raw RGBA framebuffers over `stdin` with a 28-byte header (no temp files, no JPEG encode/decode). | Minimal I/O latency and zero SSD wear. |
| **DirectML GPU Acceleration** (`onnxruntime-directml`) | Automatically enables `DmlExecutionProvider` on Windows GPUs (NVIDIA/AMD/Intel). | Cuts RapidOCR inference from **~386 ms down to ~72 ms** per frame. |
| **Stitched HUD Strip (`OCR2`)** | Stitches only the **top 42%** (headers, City Buff, Truce Agreement, Disconnect) and **bottom 26%** (Alliance, Mail, `X:Y` coords), remapping `Y` coordinates back to full-frame space. | ~2× faster routine status, shield, and screen probes. |
| **Cropped ROI (`OCR1`) + `fast_ocr`** | Hot paths (rally join strip, *March Setup* box) scan only the exact target region while skipping `pidof` and JPEG compression. | Instant reaction when joining fast rallies. |
| **`blake2b` LRU Cache + `pidof` Cache** | 64-entry downsampled frame hash cache in `ocr_daemon.py` (<0.3 ms on unchanged frames) + 30 s `pidof` cache in `engine.rs`. | Major CPU/GPU savings on static screens. |
| **Dynamic UI Scaling (`scale_ui`)** | Reference coordinates (`1080×1920`) scale dynamically to any live resolution (`540×960`, `720×1280`, etc.). | Runs 9+ BlueStacks instances at `540×960` with low RAM/CPU footprint. |
| **Portable Binary + Release ZIP** | `murderbot-rust.exe` auto-discovers `ocr_daemon.py` and `.venv-win` next to the executable; GitHub Actions packages a ready-to-run Windows ZIP. | End users can run releases without installing Rust. |

---

## 2. Safety, Anti-Ban & Guardrails

- **Humanized Taps (`human_tap`):** center-biased bell-curve jitter (±6 px), variable press duration (**45–135 ms**), and randomized human pauses.
- **Anti-*Auto-Join* & *Rally Monthly Card* Protection:**
  - `RALLY_STRIP_REF` (`y ≤ 1650`) and `parse_join_buttons` (`y ≤ 1640`) strictly exclude the bottom *Auto-Join* bar.
  - Before tapping Preset or *March*, the bot verifies via OCR that **March Setup** actually opened (`is_march_setup`). If a rally expired or failed to open, it never blindly taps the bottom-right corner.
  - `dismiss_popup()` closes *Rally Monthly Card*, sales, and exit dialogs using a safe 3-tier cascade (Android Back → top-right X → centered modal X), never touching Buy buttons.
- **Gem-Safe:** never taps `Buy` / `Subscribe` / purchase buttons. The only optional gem spend is strictly bounded by `max_gemas` for shield renewal.
- **Disconnect-Safe:** immediately pauses the account on disconnect detection (`disconnected`, `someone login`, `otro dispositivo`) and **never** taps *Quit*.
- **SvS Guard (`SvS ON`):** automatically blocks resource gathering (`recolectar`) whenever SvS mode is enabled so troops never leave your bubble.
- **`DRY-RUN` by Default:** inspect screenshots, OCR output, screens, and logs with zero taps before switching to `LIVE`.

---

## 3. Multi-Account, Bilingual OCR & Role Profiles

### BlueStacks 5 Auto-Discovery
- Parses `C:\ProgramData\BlueStacks_nxt\bluestacks.conf` to import all instances (window name, ADB port, resolution, DPI) and checks live TCP availability.
- Supports manually adding instances by port from the dashboard.

### Bilingual Game OCR (English + Spanish)
- Automatically recognizes Evony UI in both **English (`en-US`)** and **Spanish (`es-ES`)** (`Auto EN/ES`).
- Strips accents/diacritics and handles spaceless `540×960` OCR output (`AllianceWar`, `TruceAgreement`, `MonsterWar`, `RallyMonthlyCard`).
- Recognizes **17+ bosses** with bilingual aliases: *Ymir, Cerberus, Hydra, Bayard, Pan, Viking, Golem, Griffin, Ifrit, Kamaitachi, Pharaoh, Baphomet, Typhon, Sphinx, Witch, Pumpkin, Warlord*.

### 6 One-Click Role Profiles
Switching a role reconfigures the account's mode and recommended tasks instantly:

| Role | Mode | Rallies | Boss Hunt | Gather | Shield | Stamina | Maintenance |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| **👑 Main (`main`)** | `jefes` | ✅ | ✅ (`rally`) | ❌ | ✅ | ✅ | Help + Dailies |
| **🐉 Rally Setter (`rally_setter`)** | `jefes` | ✅ | ✅ (`rally`, 50 tiles) | ❌ | ✅ | ✅ | Configurable |
| **🌾 Rally Farm (`farm`)** | `rally` | ✅ | ❌ | ❌ | ✅ | ✅ | Help + Dailies + Levy + Beauty + Gifts |
| **⛏ Gatherer (`gatherer`)** | `recolectar` | ❌ | ❌ | ✅ | ✅ | ❌ | Help |
| **🐎 T1 Trainer (`trainer`)** | `rally` | ✅ | ❌ | ❌ | ✅ | ❌ | T1 Training enabled |
| **⚙ Custom (`custom`)** | Custom | Custom | Custom | Custom | Custom | Custom | Fully manual |

---

## 4. The 14 Automated Tasks

Each account tracks independent per-task timers (`last_task_ts`) in priority order:

1. **Auto-Shield (`escudo`):** reads remaining *Truce Agreement* time (`2d 17:30` / `05:12:00`) every `cada_minutos` and applies the chosen shield (`8h`, `24h`, `3d`, `7d`) when below `horas_antes` (owned items or gems within `max_gemas`).
2. **Auto-Join Rallies (`rally`):** navigates to *Alliance War → Monster War*, filters valid *Join* buttons, selects Preset (`I`–`VIII`), respects `por_vuelta` and `reserva_marchas`, supports *Bosses Only*, and includes a **one-click Farm template sync**.
3. **Boss Hunt & Auto-Setter (`boss_hunt`):** scans the World Map around alliance hive coordinates (`hive_x`, `hive_y`, `radio_alianza`), respects `reserva_estamina`, and launches **Create Rally** (5 / 10 / 30 / 60 min) or **Solo** attacks on configured bosses.
4. **Resource Gathering (`recolectar`):** searches Food, Lumber, Stone, or Ore tiles (min/max level) and dispatches marches with a Preset. **Automatically blocked when SvS Mode is ON.**
5. **Auto-Stamina (`estamina`):** reads `cur/cap` from the Monarch profile every `cada_minutos`; refills using owned items only when below `minimo_pct`.
6. **Alliance Help (`ayuda`):** opens Alliance and taps *Help All* every `cada_horas`.
7. **Daily Rewards (`diarias`):** opens Quests/Activities and taps *Claim All* every `cada_horas`.
8. **Inventory Chests (`cofres`):** opens inventory chests using *Open* buttons only (never *Buy*).
9. **Gold Levy (`recaudar`):** collects periodic *Free Levy*.
10. **Beauty (`belleza`):** periodic visits/gifts (`regalos`).
11. **Wheel (`ruleta`):** periodic wheel spins.
12. **T1 Training (`entrenar`):** trains T1 troops with configurable goal (`meta_caballos`), batch size (`por_tanda`), max cycles, and a built-in resource/batch calculator in the UI.
13. **Black Market (`mercado`):** periodic market actions bounded by a daily gem cap (`max_gemas_dia`).
14. **Gifts / Red Dots (`regalos`):** collects free gifts in the city — citizens arriving at the castle gate, the "?" gift, the gift above the castle entrance, seasonal events such as Santa Claus, and any other red-dot gift — every `cada_horas` (1 h by default, on for Farm). Only taps *Claim / Free / Open / Collect* buttons, never *Buy* or gem-priced buttons (max 3 attempts per gift, max 12 per call), and logs `✔ Regalo recogido: …` per gift with a `regalos_hoy` counter.

### No-Rallies Fallback
When Auto-Join Rallies joins **0** rallies in a cycle and the `regalos` timer is due, the account does not sit idle repeating the same city check: it runs the Gifts task (14) and then the existing periodic city tasks (Help, Dailies, Chests, Levy, Beauty), and returns to rally checks on the next cycle. In `DRY-RUN` nothing is tapped — the engine only logs `[DRY-RUN] recogería regalo: puntos rojos / ciudadanos / Santa Claus`. Rally, shield and SvS logic are unchanged.

---

## 5. Web Control Center — 7 Pages with EN / ES i18n

Served at `http://127.0.0.1:8800` in **Ant Design 5 dark theme** with a **live EN / ES language switcher** in the header (persisted in `localStorage`), Preset `I`–`VIII` dropdowns, Ant Design toggle switches, and zero frontend build steps:

1. **Overview · Accounts:** live account cards with screenshot thumbnails, screen/status/shield badges, role selector, segmented mode switcher (`Rallies` / `Bosses` / `Gather`), mini-KPIs, quick task pills, inline task editor (including T1 resource calculator), BlueStacks detection, global settings, and live activity feed.
2. **Empire · Resources & Shields:** fleet-wide coordination table with color-coded shield progress bars (green/amber/red), Evony `UP`/`DOWN` status, current screen, counters, and recent OCR tokens.
3. **Rally Management:** per-account Auto-Join table with Preset (`I`–`VIII`), marches/cycle, reserve, T1 troop, *Bosses Only*, and a top template bar to **apply settings to all Farms in one click**.
4. **Boss Hunt & Setter:** dedicated table to enable boss hunting on any account, pick mode (*Create Rally* / *Solo*), rally timer, Preset, hive radius (`15`–`300` tiles), `Hive X / Y` coordinates, and stamina reserve.
5. **Shields, Farm & T1:** unified 24/7 table for *Auto-Shield*, gathering (with SvS badge), stamina threshold, alliance help, dailies, and T1 training.
6. **Templates (`540×960`):** interactive drag-to-crop tool over any instance's live capture to save custom PNG templates into `templates_custom/`.
7. **Live Logs:** full console filterable by account and severity (`✔ Done`, `⚠ Warnings`).
