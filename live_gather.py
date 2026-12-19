"""live_gather — Real multi-account World Map Resource Tile Gathering (540x960, gem-safe).

Flow:
  1. Switches to World Map (if in City, taps bottom-right Globe).
  2. Taps the World Map Search magnifying glass.
  3. Selects resource type (food/lumber/stone/ore) via OCR and taps Search.
  4. Taps the centered tile -> taps 'Gather' -> selects configured preset -> taps 'March'.
"""

from __future__ import annotations

import time
from dataclasses import dataclass
from typing import Callable, Optional

import adb_client
import i18n_ocr
import nav
import ocr_read
import scale_ui
import screen_fsm

SEARCH_ICON_REF = (74, 1520)       # magnifying glass on World Map left side
MAP_CENTER_REF = (540, 960)        # searched tile lands centered on screen
MARCH_BTN_REF = (810, 1830)
PRESET_SLOTS_REF = {
    1: (100, 1700), 2: (210, 1700), 3: (320, 1700), 4: (430, 1700),
    5: (540, 1700), 6: (650, 1700), 7: (760, 1700), 8: (870, 1700),
}


@dataclass
class GatherConfig:
    device: str = "127.0.0.1:5555"
    resource: str = "food"         # food | lumber | stone | ore
    preset_slot: int = 3
    settle_s: float = 1.2


class LiveGatherRunner:
    def __init__(self, cfg: Optional[GatherConfig] = None,
                 adb: Optional[adb_client.AdbClient] = None,
                 read_all_fn: Optional[Callable] = None,
                 is_disconnect_fn: Optional[Callable] = None,
                 sleep_fn: Callable[[float], None] = time.sleep):
        self.cfg = cfg or GatherConfig()
        self.adb = adb or adb_client.AdbClient(self.cfg.device)
        self.read_all = read_all_fn or ocr_read.read_all
        self.is_disconnect = is_disconnect_fn or screen_fsm.is_disconnect
        self.sleep = sleep_fn

    def _tap(self, x: int, y: int, delay: Optional[float] = None) -> None:
        self.adb.tap(int(x), int(y))
        self.sleep(self.cfg.settle_s if delay is None else delay)

    def ensure_world_map(self, tries: int = 3) -> bool:
        for _ in range(tries):
            img = self.adb.screencap()
            if img is None or self.is_disconnect(img):
                return False
            wh = scale_ui.frame_size(img)
            toks = self.read_all(img)
            if nav.is_worldmap(toks):
                return True
            if nav.is_city(toks):
                gx, gy = scale_ui.scale_point(nav.CITY_GLOBE, wh)
                self._tap(gx, gy, delay=1.8)
                continue
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=1.0)
        img = self.adb.screencap()
        return img is not None and nav.is_worldmap(self.read_all(img))

    def send_one_gather(self) -> dict:
        if not self.ensure_world_map():
            return {"dispatched": False, "disconnected": False}
        img = self.adb.screencap()
        if img is None or self.is_disconnect(img):
            return {"dispatched": False, "disconnected": img is not None}
        wh = scale_ui.frame_size(img)

        # Open World Map search dialog
        sx, sy = scale_ui.scale_point(SEARCH_ICON_REF, wh)
        self._tap(sx, sy, delay=1.1)
        img2 = self.adb.screencap()
        if img2 is None or self.is_disconnect(img2):
            return {"dispatched": False, "disconnected": img2 is not None}
        toks2 = self.read_all(img2)

        res_key = self.cfg.resource if self.cfg.resource in ("food", "lumber", "stone", "ore") else "food"
        res_xy = i18n_ocr.find_token(toks2, res_key)
        if res_xy:
            self._tap(res_xy[0], res_xy[1], delay=0.6)

        search_btn = i18n_ocr.find_token(toks2, "search", ymin=scale_ui.scale_y(1100, wh))
        if not search_btn:
            return {"dispatched": False, "disconnected": False}
        self._tap(search_btn[0], search_btn[1], delay=1.6)

        # Tap centered tile -> Gather -> Preset -> March
        cx, cy = scale_ui.scale_point(MAP_CENTER_REF, wh)
        self._tap(cx, cy, delay=1.1)
        img3 = self.adb.screencap()
        if img3 is None or self.is_disconnect(img3):
            return {"dispatched": False, "disconnected": img3 is not None}
        gather_btn = i18n_ocr.find_token(self.read_all(img3), "gather")
        if not gather_btn:
            return {"dispatched": False, "disconnected": False}
        self._tap(gather_btn[0], gather_btn[1], delay=1.1)

        img4 = self.adb.screencap()
        if img4 is None or self.is_disconnect(img4):
            return {"dispatched": False, "disconnected": img4 is not None}
        toks4 = self.read_all(img4)
        if self.cfg.preset_slot in PRESET_SLOTS_REF:
            px, py = scale_ui.scale_point(PRESET_SLOTS_REF[self.cfg.preset_slot], wh)
            self._tap(px, py, delay=0.35)
        march_xy = (
            i18n_ocr.find_token(toks4, "march", exact=True)
            or scale_ui.scale_point(MARCH_BTN_REF, wh)
        )
        self._tap(march_xy[0], march_xy[1], delay=0.6)
        return {"dispatched": True, "resource": res_key, "disconnected": False}


def _selftest() -> bool:
    import numpy as np
    ok = True
    frame_540 = np.zeros((960, 540, 3), np.uint8)
    taps = []

    class FakeAdb:
        def screencap(self): return frame_540
        def tap(self, x, y): taps.append((x, y))

    seq = [
        [("X:0628", (240, 850), 0.9), ("Y:0575", (320, 850), 0.9)],          # world map
        [("Farm", (120, 520), 0.9), ("Search", (270, 760), 0.95)],            # search dialog
        [("Gather", (270, 560), 0.95)],                                       # tile radial
        [("Preset", (80, 820), 0.9), ("March", (405, 915), 0.95)],            # march setup
    ]
    idx = {"i": 0}
    def fake_ocr(img):
        i = min(idx["i"], len(seq) - 1)
        idx["i"] += 1
        return seq[i]

    r = LiveGatherRunner(
        cfg=GatherConfig(resource="food", preset_slot=3),
        adb=FakeAdb(),
        read_all_fn=fake_ocr,
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    ).send_one_gather()
    if not r["dispatched"] or taps[-1] != (405, 915):
        print(f"FAIL LiveGatherRunner: r={r} taps={taps}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
