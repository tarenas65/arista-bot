"""boss_hunter — World-map Boss & Monster Search + Rally Creation / Solo Hunt.

Fills the missing live boss-hunting capability in murder-bot (Pandora/Panda Games parity):
  - Parses EN + ES boss/monster labels from world-map OCR (e.g. 'Lv.4 Ymir', 'Nv.14 Cerbero')
  - Ranks candidates by configured priority, level range, stamina budget, and idle marches
  - Supports BOTH modes per boss target:
      * mode="rally" -> creates an Alliance War rally (5 / 10 / 30 / 60 min timer)
      * mode="solo"  -> dispatches a direct solo attack with the configured preset
  - Resolution-independent (native 540x960 scaling) and strictly gem-safe / disconnect-safe.
"""

from __future__ import annotations

import re
import time
from dataclasses import dataclass, field
from typing import Callable, Optional

import adb_client
import i18n_ocr
import ocr_read
import scale_ui
import screen_fsm

# Reference 1080x1920 coordinates (scaled dynamically to 540x960 or any resolution)
MARCH_BTN_REF = (810, 1830)
RALLY_TIMER_REFS = {
    5: (240, 960),
    10: (440, 960),
    30: (640, 960),
    60: (840, 960),
}
RALLY_CONFIRM_REF = (540, 1210)
PRESET_SLOTS_REF = {
    1: (100, 1700),
    2: (210, 1700),
    3: (320, 1700),
    4: (430, 1700),
    5: (540, 1700),
    6: (650, 1700),
    7: (760, 1700),
    8: (870, 1700),
}

# World-map spiral swipe vectors at 1080x1920 reference
MAP_SWIPES_REF = [
    (820, 960, 260, 960),   # east
    (540, 1300, 540, 620),  # south
    (260, 960, 820, 960),   # west
    (540, 620, 540, 1300),  # north
]

_LVL_RE = re.compile(r"\b(?:lv\.?|lvl\.?|nv\.?|nivel)\s*(\d{1,2})\b", re.IGNORECASE)
_COORD_X_RE = re.compile(r"x\s*:\s*0*(\d{1,4})", re.IGNORECASE)
_COORD_Y_RE = re.compile(r"y\s*:\s*0*(\d{1,4})", re.IGNORECASE)


def parse_map_coords(ocr_tokens) -> Optional[tuple[int, int]]:
    """Extract current world-map center (X, Y) from Evony's 'X:0628 Y:0575' HUD."""
    text = " ".join(str(t) for t, *_ in (ocr_tokens or []))
    mx = _COORD_X_RE.search(text)
    my = _COORD_Y_RE.search(text)
    if mx and my:
        return (int(mx.group(1)), int(my.group(1)))
    return None


def within_hive_radius(coords: Optional[tuple[int, int]],
                       hive_xy: Optional[tuple[int, int]],
                       max_distance: int) -> bool:
    """True if map coords are within `max_distance` tiles of the alliance hive."""
    if hive_xy is None or coords is None or max_distance <= 0:
        return True
    dx = coords[0] - hive_xy[0]
    dy = coords[1] - hive_xy[1]
    return (dx * dx + dy * dy) ** 0.5 <= max_distance


@dataclass
class BossTargetSpec:
    boss: str                          # canonical name e.g. "ymir", "cerberus", "hydra"
    min_level: int = 1
    max_level: int = 15
    mode: str = "rally"                # "rally" | "solo"
    rally_minutes: int = 5             # 5 | 10 | 30 | 60 (only used when mode="rally")
    preset_slot: int = 1
    stamina_cost: int = 20
    priority: int = 1                  # lower number = higher priority


@dataclass
class DetectedBoss:
    boss: str
    level: int
    xy: tuple[int, int]
    raw_text: str
    confidence: float = 1.0


@dataclass
class BossHuntConfig:
    device: str = "127.0.0.1:5555"
    targets: list[BossTargetSpec] = field(default_factory=lambda: [
        BossTargetSpec("ymir", min_level=1, max_level=5, mode="rally", rally_minutes=5, preset_slot=1, priority=1),
        BossTargetSpec("cerberus", min_level=1, max_level=4, mode="rally", rally_minutes=5, preset_slot=1, priority=2),
        BossTargetSpec("hydra", min_level=1, max_level=4, mode="rally", rally_minutes=5, preset_slot=1, priority=3),
        BossTargetSpec("viking", min_level=1, max_level=50, mode="solo", preset_slot=2, priority=4),
    ])
    min_stamina_reserve: int = 100
    max_swipes: int = 8
    settle_s: float = 0.8
    hive_x: Optional[int] = None       # Alliance hive X coordinate (None = use current keep area)
    hive_y: Optional[int] = None       # Alliance hive Y coordinate
    max_distance: int = 50             # Max tile radius from alliance hive (very close to alliance)


def parse_map_bosses(ocr_tokens) -> list[DetectedBoss]:
    """Extract boss/monster sightings from world-map OCR tokens (EN + ES)."""
    found: list[DetectedBoss] = []
    for txt, (cx, cy), conf in (ocr_tokens or []):
        if conf < 0.45:
            continue
        canon = i18n_ocr.canonical_boss(txt)
        if not canon:
            continue
        m = _LVL_RE.search(i18n_ocr.normalize(txt))
        lvl = int(m.group(1)) if m else 1
        found.append(DetectedBoss(
            boss=canon,
            level=lvl,
            xy=(int(cx), int(cy)),
            raw_text=str(txt),
            confidence=float(conf),
        ))
    return found


def select_best_boss(detected: list[DetectedBoss],
                     specs: list[BossTargetSpec],
                     current_stamina: int,
                     idle_marches: int,
                     min_stamina_reserve: int = 100) -> Optional[tuple[DetectedBoss, BossTargetSpec]]:
    """Pick the highest-priority eligible boss within level cap and stamina budget."""
    if idle_marches <= 0 or not detected or not specs:
        return None
    budget = current_stamina - min_stamina_reserve
    spec_by_boss: dict[str, list[BossTargetSpec]] = {}
    for s in specs:
        spec_by_boss.setdefault(i18n_ocr.normalize(s.boss), []).append(s)

    candidates: list[tuple[tuple[int, int], DetectedBoss, BossTargetSpec]] = []
    for d in detected:
        for s in spec_by_boss.get(d.boss, ()):
            if s.min_level <= d.level <= s.max_level and s.stamina_cost <= budget:
                candidates.append(((s.priority, -d.level), d, s))
    if not candidates:
        return None
    candidates.sort(key=lambda item: item[0])
    _, best_boss, best_spec = candidates[0]
    return best_boss, best_spec


class BossHunter:
    """Scans the world map and launches a boss rally or solo attack."""

    def __init__(self, cfg: Optional[BossHuntConfig] = None,
                 adb: Optional[adb_client.AdbClient] = None,
                 read_all_fn: Optional[Callable] = None,
                 is_disconnect_fn: Optional[Callable] = None,
                 sleep_fn: Callable[[float], None] = time.sleep):
        self.cfg = cfg or BossHuntConfig()
        self.adb = adb or adb_client.AdbClient(self.cfg.device)
        self.read_all = read_all_fn or ocr_read.read_all
        self.is_disconnect = is_disconnect_fn or screen_fsm.is_disconnect
        self.sleep = sleep_fn

    def _tap(self, x: int, y: int, delay: Optional[float] = None) -> None:
        self.adb.tap(int(x), int(y))
        self.sleep(self.cfg.settle_s if delay is None else delay)

    def dispatch(self, target: DetectedBoss, spec: BossTargetSpec) -> bool:
        """Tap boss on map -> choose Attack (solo) or Alliance War (rally) -> Preset -> March."""
        self._tap(target.xy[0], target.xy[1])
        img = self.adb.screencap()
        if img is None or self.is_disconnect(img):
            return False
        wh = scale_ui.frame_size(img)
        toks = self.read_all(img)

        if spec.mode == "rally":
            btn = i18n_ocr.find_token(toks, "rally")
            if not btn:
                return False
            self._tap(btn[0], btn[1])
            # Pick rally timer (5/10/30/60 min) and confirm rally creation
            t_ref = RALLY_TIMER_REFS.get(spec.rally_minutes, RALLY_TIMER_REFS[5])
            tx, ty = scale_ui.scale_point(t_ref, wh)
            self._tap(tx, ty, delay=0.35)
            cx, cy = scale_ui.scale_point(RALLY_CONFIRM_REF, wh)
            self._tap(cx, cy)
        else:
            btn = i18n_ocr.find_token(toks, "attack")
            if not btn:
                return False
            self._tap(btn[0], btn[1])

        # March setup screen -> select preset -> March
        img2 = self.adb.screencap()
        if img2 is None or self.is_disconnect(img2):
            return False
        toks2 = self.read_all(img2)
        if spec.preset_slot in PRESET_SLOTS_REF:
            px, py = scale_ui.scale_point(PRESET_SLOTS_REF[spec.preset_slot], wh)
            self._tap(px, py, delay=0.30)
        march_xy = (
            i18n_ocr.find_token(toks2, "march", exact=True)
            or scale_ui.scale_point(MARCH_BTN_REF, wh)
        )
        self._tap(march_xy[0], march_xy[1], delay=0.5)
        return True

    def hunt_once(self, current_stamina: int = 500, idle_marches: int = 1) -> dict:
        """Scan up to `max_swipes` map views and dispatch the best matching boss."""
        if idle_marches <= 0:
            return {"bosses_hunted": 0, "disconnected": False}
        for step in range(self.cfg.max_swipes + 1):
            img = self.adb.screencap()
            if img is None:
                break
            if self.is_disconnect(img):
                return {"bosses_hunted": 0, "disconnected": True}
            toks = self.read_all(img)
            cur_xy = parse_map_coords(toks)
            hive_xy = (
                (self.cfg.hive_x, self.cfg.hive_y)
                if (self.cfg.hive_x is not None and self.cfg.hive_y is not None)
                else cur_xy
            )
            if not within_hive_radius(cur_xy, hive_xy, self.cfg.max_distance):
                continue
            detected = parse_map_bosses(toks)
            pick = select_best_boss(
                detected, self.cfg.targets,
                current_stamina=current_stamina,
                idle_marches=idle_marches,
                min_stamina_reserve=self.cfg.min_stamina_reserve,
            )
            if pick is not None:
                boss, spec = pick
                if self.dispatch(boss, spec):
                    return {
                        "bosses_hunted": 1,
                        "boss": boss.boss,
                        "level": boss.level,
                        "mode": spec.mode,
                        "disconnected": False,
                    }
                return {"bosses_hunted": 0, "disconnected": False}
            if step < self.cfg.max_swipes:
                wh = scale_ui.frame_size(img)
                x0, y0, x1, y1 = MAP_SWIPES_REF[step % len(MAP_SWIPES_REF)]
                sx0, sy0 = scale_ui.scale_point((x0, y0), wh)
                sx1, sy1 = scale_ui.scale_point((x1, y1), wh)
                self.adb.swipe(sx0, sy0, sx1, sy1, dur_ms=420)
                self.sleep(self.cfg.settle_s)
        return {"bosses_hunted": 0, "disconnected": False}


def _selftest() -> bool:
    import numpy as np
    ok = True

    # 1) Bilingual EN + ES boss parsing
    toks = [
        ("Nv.14 Cerbero", (260, 400), 0.91),
        ("Lv.4 Ymir", (310, 520), 0.94),
        ("Esfinge Nv.2", (180, 300), 0.88),
    ]
    bosses = parse_map_bosses(toks)
    if [(b.boss, b.level) for b in bosses] != [("cerberus", 14), ("ymir", 4), ("sphinx", 2)]:
        print(f"FAIL parse_map_bosses: {bosses}")
        ok = False

    # 2) Policy picks highest priority within level cap & stamina budget
    cfg = BossHuntConfig()
    pick = select_best_boss(bosses, cfg.targets, current_stamina=300, idle_marches=2)
    if not pick or pick[0].boss != "ymir" or pick[1].mode != "rally":
        print(f"FAIL select_best_boss: {pick}")
        ok = False

    # 3) End-to-end rally dispatch on mocked 540x960 frame
    frame_540 = np.zeros((960, 540, 3), np.uint8)
    taps = []

    class FakeAdb:
        def screencap(self):
            return frame_540
        def tap(self, x, y):
            taps.append((x, y))
        def swipe(self, *a, **k):
            pass

    ocr_seq = [
        [("Lv.4 Ymir", (310, 520), 0.94)],                                  # world map
        [("Guerra de Alianza", (270, 620), 0.92), ("Atacar", (150, 620), 0.9)],  # boss radial
        [("Preajuste", (100, 820), 0.9), ("Marchar", (405, 915), 0.95)],    # march setup
    ]
    idx = {"i": 0}

    def fake_ocr(img):
        i = min(idx["i"], len(ocr_seq) - 1)
        idx["i"] += 1
        return ocr_seq[i]

    hunter = BossHunter(
        cfg=cfg,
        adb=FakeAdb(),
        read_all_fn=fake_ocr,
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    )
    res = hunter.hunt_once(current_stamina=500, idle_marches=1)
    if res.get("bosses_hunted") != 1 or res.get("boss") != "ymir" or res.get("mode") != "rally":
        print(f"FAIL hunt_once rally: {res}")
        ok = False
    # Expect: tap boss -> tap Guerra de Alianza -> tap 5m timer (120,480) -> confirm (270,605) -> preset1 (50,850) -> March (405,915)
    if taps != [(310, 520), (270, 620), (120, 480), (270, 605), (50, 850), (405, 915)]:
        print(f"FAIL hunt_once taps: {taps}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
