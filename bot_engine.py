"""bot_engine.py — Persistent per-account config, task scheduler, and live log store
for the Windows Multi-Account Evony Control Center (Pandora Games / ESB-TKR parity).

Safe by default:
  - Accounts start STOPPED and in `dry_run=True` mode until explicitly switched to LIVE.
  - Strictly GEM-SAFE: never taps Buy/Quit/Instant Finish.
  - Disconnect isolation: if any account sees the disconnect popup, that account pauses.
"""

from __future__ import annotations

import json
import re
import threading
import time
from collections import deque
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Optional

import cv2

import adb_client
import boss_hunter
import config
import fast_rally
import i18n_ocr
import live_dailies
import live_gather
import live_shield
import live_stamina
import multi_account
import nav
import ocr_read
import scale_ui
import screen_fsm

HERE = Path(__file__).resolve().parent
DEFAULT_CONFIG_PATH = HERE / "accounts.json"

ALL_BOSSES = [
    "ymir", "cerberus", "hydra", "bayard", "pan", "viking",
    "golem", "griffin", "ifrit", "kamaitachi", "pharaoh",
    "baphomet", "typhon", "sphinx", "witch", "pumpkin",
]

_SHIELD_RE = re.compile(r"\b(?:\d+d\s*\d{1,2}:\d{2}|\d{1,2}:\d{2}:\d{2})\b")


@dataclass
class RallySettings:
    enabled: bool = True
    preset_slot: int = 1
    max_marches: int = 5
    reserved_free_marches: int = 0
    only_boss: bool = True
    max_seconds_left: int = 300
    allowed_bosses: list[str] = field(default_factory=lambda: [
        "ymir", "cerberus", "hydra", "bayard", "pan", "viking", "sphinx", "witch",
    ])
    use_builtin_autojoin: bool = False


@dataclass
class BossHuntSettings:
    enabled: bool = False
    mode: str = "rally"                # "rally" | "solo"
    rally_minutes: int = 5             # 5 | 10 | 30 | 60
    preset_slot: int = 1
    min_stamina_reserve: int = 200
    max_swipes: int = 6
    hive_x: Optional[int] = None
    hive_y: Optional[int] = None
    max_distance: int = 50             # Radio cercano a la alianza (tiles)
    targets: list[dict] = field(default_factory=lambda: [
        {"boss": "ymir", "min_level": 1, "max_level": 5, "priority": 1},
        {"boss": "cerberus", "min_level": 1, "max_level": 4, "priority": 2},
        {"boss": "hydra", "min_level": 1, "max_level": 4, "priority": 3},
        {"boss": "viking", "min_level": 1, "max_level": 50, "priority": 4},
    ])


@dataclass
class ShieldSettings:
    enabled: bool = True
    renew_below_hours: float = 2.0
    duration_hours: int = 24           # 8 | 24 | 72
    alert_on_red_blink: bool = True


@dataclass
class GatherSettings:
    enabled: bool = False
    resource: str = "food"             # food | lumber | stone | ore
    min_level: int = 10
    max_level: int = 16
    marches: int = 2
    preset_slot: int = 3


@dataclass
class DailiesSettings:
    auto_stamina: bool = True
    stamina_threshold: int = 3000
    alliance_help: bool = True
    city_collect: bool = True
    daily_rewards: bool = True
    shrine_offer: bool = False


@dataclass
class AccountConfig:
    instance_id: str
    name: str
    device: str
    port: int
    role: str = "farm"                 # "main" | "farm" | "alt"
    evony_pkg: str = config.EVONY_PKG
    width: int = 540
    height: int = 960
    running: bool = False              # per-account start/stop
    cooldown_s: float = 15.0
    rally: RallySettings = field(default_factory=RallySettings)
    boss_hunt: BossHuntSettings = field(default_factory=BossHuntSettings)
    shield: ShieldSettings = field(default_factory=ShieldSettings)
    gather: GatherSettings = field(default_factory=GatherSettings)
    dailies: DailiesSettings = field(default_factory=DailiesSettings)

    @classmethod
    def from_dict(cls, d: dict) -> "AccountConfig":
        return cls(
            instance_id=d["instance_id"],
            name=d["name"],
            device=d["device"],
            port=int(d["port"]),
            role=d.get("role", "farm"),
            evony_pkg=d.get("evony_pkg", config.EVONY_PKG),
            width=int(d.get("width", 540)),
            height=int(d.get("height", 960)),
            running=bool(d.get("running", False)),
            cooldown_s=float(d.get("cooldown_s", 15.0)),
            rally=RallySettings(**d.get("rally", {})),
            boss_hunt=BossHuntSettings(**d.get("boss_hunt", {})),
            shield=ShieldSettings(**d.get("shield", {})),
            gather=GatherSettings(**d.get("gather", {})),
            dailies=DailiesSettings(**d.get("dailies", {})),
        )


def parse_shield_hours(shield_str: str) -> Optional[float]:
    """Convert '2d 17:29' or '14:35:41' to approximate remaining hours."""
    if not shield_str or shield_str == "—":
        return None
    s = shield_str.strip().lower()
    m_day = re.match(r"(\d+)d\s*(\d{1,2}):(\d{2})", s)
    if m_day:
        return int(m_day.group(1)) * 24 + int(m_day.group(2)) + int(m_day.group(3)) / 60.0
    m_hms = re.match(r"(\d{1,2}):(\d{2}):(\d{2})", s)
    if m_hms:
        return int(m_hms.group(1)) + int(m_hms.group(2)) / 60.0 + int(m_hms.group(3)) / 3600.0
    return None


def _extract_shield(toks) -> str:
    for txt, _, cf in (toks or []):
        if cf < 0.5:
            continue
        m = _SHIELD_RE.search(str(txt))
        if m:
            return m.group(0)
    return "—"


class BotEngine:
    """Central state, config persistence, live screenshot cache, and per-account runner."""

    def __init__(self, config_path: Path = DEFAULT_CONFIG_PATH):
        self.config_path = Path(config_path)
        self.lock = threading.Lock()
        self.dry_run: bool = True      # Safe default: simulation until switched to LIVE
        self.accounts: dict[str, AccountConfig] = {}
        self.runtime: dict[str, dict] = {}
        self.shots: dict[int, bytes] = {}
        self._clients: dict[str, adb_client.AdbClient] = {}
        self.logs: deque[dict] = deque(maxlen=300)
        self._stop_evt = threading.Event()
        self._loop_thread: Optional[threading.Thread] = None
        self.load_or_discover()

    def _client(self, device: str) -> adb_client.AdbClient:
        with self.lock:
            cli = self._clients.get(device)
            if cli is None:
                cli = adb_client.AdbClient(device)
                self._clients[device] = cli
            return cli

    def log(self, level: str, account: str, msg: str) -> None:
        entry = {
            "ts": time.strftime("%H:%M:%S"),
            "level": level,
            "account": account,
            "msg": msg,
        }
        with self.lock:
            self.logs.appendleft(entry)

    def load_or_discover(self) -> None:
        saved: dict[str, AccountConfig] = {}
        if self.config_path.is_file():
            try:
                raw = json.loads(self.config_path.read_text(encoding="utf-8"))
                for item in raw.get("accounts", []):
                    ac = AccountConfig.from_dict(item)
                    ac.running = False  # Always boot safely stopped
                    saved[ac.device] = ac
            except Exception as exc:
                self.log("warn", "SYSTEM", f"Could not load accounts.json: {exc}")

        discovered = adb_client.discover_bluestacks(check_online=True)
        with self.lock:
            for idx, inst in enumerate(discovered):
                if not inst.online and inst.device not in saved:
                    continue
                if inst.device in saved:
                    ac = saved[inst.device]
                    ac.name = inst.display_name
                    ac.width = inst.width
                    ac.height = inst.height
                else:
                    role = "main" if idx == 0 else "farm"
                    enable_boss = (role == "main") or ("sanman chefi" in inst.display_name.lower())
                    ac = AccountConfig(
                        instance_id=inst.instance_id,
                        name=inst.display_name,
                        device=inst.device,
                        port=inst.adb_port,
                        role=role,
                        width=inst.width,
                        height=inst.height,
                        rally=RallySettings(enabled=True, preset_slot=1, max_marches=6 if role == "main" else 5),
                        boss_hunt=BossHuntSettings(enabled=enable_boss, mode="rally", rally_minutes=5, max_distance=50),
                        shield=ShieldSettings(enabled=True, renew_below_hours=2.0, duration_hours=24),
                        gather=GatherSettings(enabled=False),
                        dailies=DailiesSettings(auto_stamina=True),
                    )
                self.accounts[ac.device] = ac
                self.runtime.setdefault(ac.device, {
                    "online": bool(inst.online),
                    "evony_up": False,
                    "resolution": f"{ac.width}x{ac.height}",
                    "screen": "scanning...",
                    "shield": "—",
                    "shield_hours": None,
                    "rallies_joined": 0,
                    "bosses_hunted": 0,
                    "cycles": 0,
                    "disconnected": False,
                    "ocr_preview": [],
                    "updated_at": time.strftime("%H:%M:%S"),
                    "last_action": "Listo (detenido)",
                    "error": "",
                })
        self.save_config()
        self.log("info", "SYSTEM", f"Cargadas {len(self.accounts)} instancia(s) desde BlueStacks (modo DRY-RUN seguro).")

    def save_config(self) -> None:
        with self.lock:
            payload = {
                "dry_run": self.dry_run,
                "accounts": [asdict(a) for a in sorted(self.accounts.values(), key=lambda x: x.port)],
            }
        self.config_path.write_text(json.dumps(payload, indent=2), encoding="utf-8")

    def update_account(self, device: str, patch: dict) -> Optional[dict]:
        with self.lock:
            ac = self.accounts.get(device)
            if not ac:
                return None
            for k in ("role", "cooldown_s", "running"):
                if k in patch:
                    setattr(ac, k, patch[k])
            for sub, cls_t in (
                ("rally", RallySettings),
                ("boss_hunt", BossHuntSettings),
                ("shield", ShieldSettings),
                ("gather", GatherSettings),
                ("dailies", DailiesSettings),
            ):
                if sub in patch and isinstance(patch[sub], dict):
                    cur = asdict(getattr(ac, sub))
                    cur.update(patch[sub])
                    setattr(ac, sub, cls_t(**cur))
            if "running" in patch:
                rt = self.runtime[device]
                if patch["running"]:
                    rt["disconnected"] = False
                    rt["last_action"] = "Iniciado" + (" (DRY-RUN)" if self.dry_run else " (LIVE)")
                else:
                    rt["last_action"] = "Detenido por usuario"
            name = ac.name
        self.save_config()
        self.log("info", name, f"Configuración actualizada ({', '.join(patch.keys())})")
        return self.get_account_view(device)

    def apply_to_farms(self, section: str, data: dict) -> int:
        count = 0
        with self.lock:
            devs = [d for d, a in self.accounts.items() if a.role == "farm"]
        for d in devs:
            self.update_account(d, {section: data})
            count += 1
        self.log("info", "SYSTEM", f"Plantilla '{section}' aplicada a {count} granja(s).")
        return count

    def set_all_running(self, running: bool) -> None:
        with self.lock:
            for d, ac in self.accounts.items():
                ac.running = running
                if running:
                    self.runtime[d]["disconnected"] = False
                    self.runtime[d]["last_action"] = "Iniciado" + (" (DRY-RUN)" if self.dry_run else " (LIVE)")
                else:
                    self.runtime[d]["last_action"] = "Detenido"
        self.save_config()
        self.log("info", "SYSTEM", f"{'Iniciadas' if running else 'Detenidas'} todas las cuentas.")

    def probe_one(self, device: str) -> Optional[dict]:
        with self.lock:
            ac = self.accounts.get(device)
        if not ac:
            return None
        online = adb_client.is_port_open(ac.port)
        rt_patch = {
            "online": online,
            "updated_at": time.strftime("%H:%M:%S"),
            "error": "",
        }
        if not online:
            rt_patch.update({"evony_up": False, "screen": "offline"})
            with self.lock:
                self.runtime[device].update(rt_patch)
            return self.get_account_view(device)

        try:
            cli = self._client(ac.device)
            cli.ensure_connected(timeout=10.0)
            evony_up, sz = cli.probe_status(ac.evony_pkg)
            img = cli.screencap()
            rt_patch["evony_up"] = evony_up
            if sz:
                rt_patch["resolution"] = f"{sz[0]}x{sz[1]}"
            if img is not None:
                ok, buf = cv2.imencode(".jpg", img, [int(cv2.IMWRITE_JPEG_QUALITY), 75])
                if ok:
                    with self.lock:
                        self.shots[ac.port] = buf.tobytes()
                if screen_fsm.is_disconnect(img):
                    rt_patch["screen"] = "disconnect"
                    rt_patch["disconnected"] = True
                else:
                    toks = ocr_read.read_all(img, cache=True)
                    hint = ocr_read.screen_hint(img, tokens=toks)
                    low = i18n_ocr.join_tokens(toks)
                    if hint:
                        rt_patch["screen"] = hint
                    elif "truceagreement" in low.replace(" ", "") or "city buff" in low:
                        rt_patch["screen"] = "city_buff"
                    elif nav.is_city(toks):
                        rt_patch["screen"] = "city"
                    elif nav.is_worldmap(toks):
                        rt_patch["screen"] = "world_map"
                    elif i18n_ocr.has_any(low, "alliance_war"):
                        rt_patch["screen"] = "alliance_war"
                    else:
                        rt_patch["screen"] = "other"
                    sh = _extract_shield(toks)
                    if sh != "—":
                        rt_patch["shield"] = sh
                        rt_patch["shield_hours"] = parse_shield_hours(sh)
                    rt_patch["ocr_preview"] = [str(t) for t, _, cf in toks if cf >= 0.65][:5]
            else:
                rt_patch["screen"] = "no_frame"
        except Exception as exc:
            rt_patch["error"] = str(exc)
            rt_patch["screen"] = "error"

        with self.lock:
            self.runtime[device].update(rt_patch)
        return self.get_account_view(device)

    def refresh_all(self) -> None:
        from concurrent.futures import ThreadPoolExecutor
        with self.lock:
            devs = [a.device for a in sorted(self.accounts.values(), key=lambda x: x.port)]
        if len(devs) <= 1:
            for d in devs:
                self.probe_one(d)
        else:
            with ThreadPoolExecutor(max_workers=min(4, len(devs))) as pool:
                list(pool.map(self.probe_one, devs))
        self.log("info", "SYSTEM", f"Escaneo completo de {len(devs)} instancia(s) finalizado.")

    def _run_account_cycle(self, ac: AccountConfig) -> None:
        with self.lock:
            rt = self.runtime[ac.device]
            if rt.get("disconnected"):
                return
        self.probe_one(ac.device)
        with self.lock:
            rt = dict(self.runtime[ac.device])
        if not rt["online"] or not rt["evony_up"] or rt.get("disconnected"):
            if rt.get("disconnected"):
                self.log("warn", ac.name, "Desconexión detectada — cuenta pausada por seguridad.")
            return

        # Check shield threshold alert
        sh_h = rt.get("shield_hours")
        if ac.shield.enabled and sh_h is not None and sh_h < ac.shield.renew_below_hours:
            self.log("warn", ac.name, f"Burbuja baja ({rt['shield']} < {ac.shield.renew_below_hours}h).")

        if self.dry_run:
            tasks_on = []
            if ac.rally.enabled:
                tasks_on.append(f"Rally(P{ac.rally.preset_slot}, max {ac.rally.max_marches})")
            if ac.boss_hunt.enabled:
                tasks_on.append(f"Boss({ac.boss_hunt.mode})")
            if ac.shield.enabled:
                tasks_on.append(f"Shield(<{ac.shield.renew_below_hours}h)")
            if ac.gather.enabled:
                tasks_on.append(f"Gather({ac.gather.resource})")
            summary = f"[DRY-RUN] screen={rt['screen']} | {', '.join(tasks_on) or 'sin tareas'}"
            with self.lock:
                self.runtime[ac.device]["cycles"] += 1
                self.runtime[ac.device]["last_action"] = summary
            self.log("info", ac.name, summary)
            return

        # LIVE mode (gem-safe + disconnect-safe)
        cli = self._client(ac.device)
        joined = 0
        hunted = 0
        actions_done = []
        nav_note = rt["screen"]

        # 1) Auto-Shield: check & renew with owned Truce Agreement if below threshold
        sh_h = rt.get("shield_hours")
        if ac.shield.enabled and (sh_h is None or sh_h < ac.shield.renew_below_hours):
            sr = live_shield.LiveShieldRunner(
                cfg=live_shield.ShieldConfig(
                    device=ac.device,
                    renew_below_hours=ac.shield.renew_below_hours,
                    duration_hours=ac.shield.duration_hours,
                ),
                adb=cli,
            ).check_and_renew()
            if sr.get("disconnected"):
                with self.lock:
                    self.runtime[ac.device]["disconnected"] = True
                self.log("warn", ac.name, "Desconexión durante Auto-Shield — pausado.")
                return
            if sr.get("shield"):
                with self.lock:
                    self.runtime[ac.device]["shield"] = sr["shield"]
                    self.runtime[ac.device]["shield_hours"] = sr.get("hours")
            if sr.get("renewed"):
                actions_done.append(f"Shield {ac.shield.duration_hours}h")
                self.log("ok", ac.name, f"Burbuja renovada ({ac.shield.duration_hours}h) → {sr.get('shield')}.")

        # 2) Auto-Join Rallies (auto-navigates City Buff / Alliance -> Alliance War)
        if ac.rally.enabled:
            fr = fast_rally.FastRallyRunner(
                cfg=fast_rally.FastRallyConfig(
                    device=ac.device,
                    max_marches=max(1, ac.rally.max_marches - ac.rally.reserved_free_marches),
                    preset_slot=ac.rally.preset_slot,
                ),
                adb=cli,
            )
            on_war = (rt["screen"] == "alliance_war")
            if not on_war:
                self.log("info", ac.name, f"Navegando desde {rt['screen']} → Alliance War...")
                on_war = fr.open_monster_war(tries=2)
                nav_note = "alliance_war" if on_war else rt["screen"]
            if on_war:
                r = fr.join_cycle()
                joined = r.get("rallies_joined", 0)
                if r.get("disconnected"):
                    with self.lock:
                        self.runtime[ac.device]["disconnected"] = True
                    self.log("warn", ac.name, "Desconexión durante Auto-Join — pausado.")
                    return
                if joined:
                    actions_done.append(f"+{joined} rallies")
                    self.log("ok", ac.name, f"Unido a {joined} rally(s) con Preset {ac.rally.preset_slot}.")
                else:
                    self.log("info", ac.name, "En Alliance War — sin rallies nuevos disponibles ahora.")
            else:
                self.log("warn", ac.name, "No se pudo abrir Alliance War en este ciclo; reintentando.")

        # 3) Alliance Help & Gifts (every 3rd cycle)
        cycle_num = rt.get("cycles", 0)
        if (ac.dailies.alliance_help or ac.dailies.daily_rewards) and cycle_num % 3 == 1:
            dr = live_dailies.LiveDailiesRunner(
                cfg=live_dailies.DailiesConfig(
                    device=ac.device,
                    alliance_help=ac.dailies.alliance_help,
                    alliance_gifts=ac.dailies.daily_rewards,
                ),
                adb=cli,
            ).run_cycle()
            if dr.get("helped"):
                actions_done.append("HelpAll")
                self.log("ok", ac.name, "Ayuda de alianza enviada (Help All).")
            if dr.get("gifts_claimed"):
                actions_done.append("Gifts")
                self.log("ok", ac.name, "Regalos de alianza reclamados.")

        # 4) Auto-Stamina (every 5th cycle, gem-safe owned items only)
        if ac.dailies.auto_stamina and cycle_num % 5 == 2:
            st_res = live_stamina.LiveStaminaRunner(
                cfg=live_stamina.StaminaConfig(
                    device=ac.device,
                    threshold=ac.dailies.stamina_threshold,
                ),
                adb=cli,
            ).top_up_if_low()
            if st_res.get("topped_up"):
                actions_done.append("Stamina+")
                self.log("ok", ac.name, f"Estamina recargada con ítems propios (estaba en {st_res.get('stamina')}).")

        # 5) Gather Tiles (if enabled)
        if ac.gather.enabled:
            gr = live_gather.LiveGatherRunner(
                cfg=live_gather.GatherConfig(
                    device=ac.device,
                    resource=ac.gather.resource,
                    preset_slot=ac.gather.preset_slot,
                ),
                adb=cli,
            ).send_one_gather()
            if gr.get("dispatched"):
                actions_done.append(f"Gather:{ac.gather.resource}")
                self.log("ok", ac.name, f"Marcha de recolección enviada ({ac.gather.resource}).")

        # 6) Boss Hunter (if enabled)
        if ac.boss_hunt.enabled:
            specs = [
                boss_hunter.BossTargetSpec(
                    boss=t["boss"],
                    min_level=int(t.get("min_level", 1)),
                    max_level=int(t.get("max_level", 10)),
                    mode=ac.boss_hunt.mode,
                    rally_minutes=ac.boss_hunt.rally_minutes,
                    preset_slot=ac.boss_hunt.preset_slot,
                    priority=int(t.get("priority", 5)),
                )
                for t in ac.boss_hunt.targets
            ]
            # Ensure on world map before scanning
            lg = live_gather.LiveGatherRunner(
                cfg=live_gather.GatherConfig(device=ac.device), adb=cli
            )
            if lg.ensure_world_map(tries=2):
                bh = boss_hunter.BossHunter(
                    cfg=boss_hunter.BossHuntConfig(
                        device=ac.device,
                        targets=specs,
                        min_stamina_reserve=ac.boss_hunt.min_stamina_reserve,
                        max_swipes=min(2, ac.boss_hunt.max_swipes),
                        hive_x=ac.boss_hunt.hive_x,
                        hive_y=ac.boss_hunt.hive_y,
                        max_distance=ac.boss_hunt.max_distance,
                    ),
                    adb=cli,
                )
                r = bh.hunt_once(current_stamina=500, idle_marches=1)
                hunted = r.get("bosses_hunted", 0)
                if hunted:
                    actions_done.append(f"Boss:{r.get('boss')}L{r.get('level')}")
                    self.log("ok", ac.name, f"Jefe despachado: {r.get('boss')} L{r.get('level')} ({r.get('mode')}).")

        # Refresh live screenshot only when we acted or navigated to a different screen
        if actions_done or nav_note != rt["screen"]:
            self.probe_one(ac.device)
        summary = ", ".join(actions_done) if actions_done else f"{nav_note} · sin novedades"
        with self.lock:
            self.runtime[ac.device]["cycles"] += 1
            self.runtime[ac.device]["rallies_joined"] += joined
            self.runtime[ac.device]["bosses_hunted"] += hunted
            self.runtime[ac.device]["last_action"] = f"[LIVE] {summary}"

    def start_background_loop(self, skip_initial_scan: bool = False) -> None:
        if self._loop_thread and self._loop_thread.is_alive():
            return

        def _loop():
            from concurrent.futures import ThreadPoolExecutor
            if not skip_initial_scan:
                self.refresh_all()
            last_run: dict[str, float] = {}
            in_flight: set[str] = set()
            pool = ThreadPoolExecutor(max_workers=3)

            def _wrapped(acc: AccountConfig):
                try:
                    self._run_account_cycle(acc)
                finally:
                    with self.lock:
                        in_flight.discard(acc.device)

            while not self._stop_evt.is_set():
                now = time.time()
                with self.lock:
                    active = [
                        ac for ac in self.accounts.values()
                        if ac.running and ac.device not in in_flight
                    ]
                for ac in active:
                    if now - last_run.get(ac.device, 0.0) >= ac.cooldown_s:
                        last_run[ac.device] = now
                        with self.lock:
                            in_flight.add(ac.device)
                        pool.submit(_wrapped, ac)
                time.sleep(1.0)

        self._loop_thread = threading.Thread(target=_loop, daemon=True)
        self._loop_thread.start()

    def get_account_view(self, device: str) -> Optional[dict]:
        with self.lock:
            ac = self.accounts.get(device)
            if not ac:
                return None
            return {
                "config": asdict(ac),
                "runtime": dict(self.runtime.get(device, {})),
            }

    def snapshot(self) -> dict:
        with self.lock:
            accs = [
                {
                    "config": asdict(ac),
                    "runtime": dict(self.runtime.get(ac.device, {})),
                }
                for ac in sorted(self.accounts.values(), key=lambda x: x.port)
            ]
            logs = list(self.logs)[:120]
        return {
            "dry_run": self.dry_run,
            "adb_bin": adb_client.find_adb(),
            "all_bosses": ALL_BOSSES,
            "accounts": accs,
            "logs": logs,
        }
