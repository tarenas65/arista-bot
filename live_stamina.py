"""live_stamina — Multi-account 540x960 Auto-Stamina top-up (gem-safe).

Upgrades legacy single-instance 1080x1920 `stamina.py` to work on any BlueStacks
instance at 540x960 (or 1080x1920) via `AdbClient`, using EN + ES OCR.
GEM-SAFE: only ever taps owned green 'Use (<qty>)' buttons, never 'Buy'.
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

AVATAR_REF = (70, 60)
STAMINA_PLUS_REF = (492, 1410)
SLIDER_START_REF = (290, 1010)
SLIDER_END_REF = (870, 1010)


@dataclass
class StaminaConfig:
    device: str = "127.0.0.1:5555"
    threshold: int = 3000
    settle_s: float = 1.2


def parse_stamina_int(ocr_tokens, frame_wh: tuple[int, int]) -> Optional[int]:
    y_lo = scale_ui.scale_y(1320, frame_wh)
    y_hi = scale_ui.scale_y(1490, frame_wh)
    for txt, (cx, cy), cf in (ocr_tokens or []):
        ts = str(txt).replace(" ", "")
        if "/" in ts and y_lo <= cy <= y_hi and any(c.isdigit() for c in ts):
            digits = "".join(c for c in ts.split("/")[0] if c.isdigit())
            if digits:
                return int(digits)
    return None


class LiveStaminaRunner:
    def __init__(self, cfg: Optional[StaminaConfig] = None,
                 adb: Optional[adb_client.AdbClient] = None,
                 read_all_fn: Optional[Callable] = None,
                 is_disconnect_fn: Optional[Callable] = None,
                 sleep_fn: Callable[[float], None] = time.sleep):
        self.cfg = cfg or StaminaConfig()
        self.adb = adb or adb_client.AdbClient(self.cfg.device)
        self.read_all = read_all_fn or ocr_read.read_all
        self.is_disconnect = is_disconnect_fn or screen_fsm.is_disconnect
        self.sleep = sleep_fn

    def _tap(self, x: int, y: int, delay: Optional[float] = None) -> None:
        self.adb.tap(int(x), int(y))
        self.sleep(self.cfg.settle_s if delay is None else delay)

    def top_up_if_low(self) -> dict:
        img = self.adb.screencap()
        if img is None or self.is_disconnect(img):
            return {"ok": False, "topped_up": False, "stamina": None, "disconnected": img is not None}
        wh = scale_ui.frame_size(img)
        # Tap Monarch avatar top-left
        ax, ay = scale_ui.scale_point(AVATAR_REF, wh)
        self._tap(ax, ay)
        img2 = self.adb.screencap()
        if img2 is None or self.is_disconnect(img2):
            return {"ok": False, "topped_up": False, "stamina": None, "disconnected": img2 is not None}
        toks2 = self.read_all(img2)
        if not i18n_ocr.has_any(i18n_ocr.join_tokens(toks2), "monarch"):
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=0.8)
            return {"ok": False, "topped_up": False, "stamina": None, "disconnected": False}

        cur = parse_stamina_int(toks2, wh)
        if cur is None or cur >= self.cfg.threshold:
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=0.8)
            return {"ok": True, "topped_up": False, "stamina": cur, "disconnected": False}

        # Open stamina Use Item popup
        px, py = scale_ui.scale_point(STAMINA_PLUS_REF, wh)
        self._tap(px, py)
        img3 = self.adb.screencap()
        if img3 is None or self.is_disconnect(img3):
            return {"ok": False, "topped_up": False, "stamina": cur, "disconnected": img3 is not None}
        toks3 = self.read_all(img3)
        min_x = scale_ui.scale_x(720, wh)
        uses = [
            (int(cx), int(cy)) for txt, (cx, cy), cf in toks3
            if cx >= min_x and i18n_ocr.has_any(txt, "use") and "(" in str(txt)
        ]
        if not uses:
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=0.8)
            return {"ok": True, "topped_up": False, "stamina": cur, "reason": "no_owned_stamina", "disconnected": False}

        uses.sort(key=lambda p: p[1])
        self._tap(*uses[-1], delay=0.8)
        sx0, sy0 = scale_ui.scale_point(SLIDER_START_REF, wh)
        sx1, sy1 = scale_ui.scale_point(SLIDER_END_REF, wh)
        self.adb.swipe(sx0, sy0, sx1, sy1, dur_ms=400)
        self.sleep(0.9)
        img4 = self.adb.screencap()
        toks4 = self.read_all(img4) if img4 is not None else []
        confirm = i18n_ocr.find_token(toks4, "use", ymin=scale_ui.scale_y(1150, wh), exact=True)
        if confirm:
            self._tap(confirm[0], confirm[1], delay=0.9)
        bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
        self._tap(bx, by, delay=0.8)
        return {"ok": True, "topped_up": True, "stamina": cur, "disconnected": False}


def _selftest() -> bool:
    import numpy as np
    ok = True
    frame_540 = np.zeros((960, 540, 3), np.uint8)
    taps, swipes = [], []

    class FakeAdb:
        def screencap(self): return frame_540
        def tap(self, x, y): taps.append((x, y))
        def swipe(self, *a, **k): swipes.append(a)

    seq = [
        [("Monarch", (270, 50), 0.9), ("1,200/100", (200, 705), 0.9)],
        [("Use Item", (270, 200), 0.9), ("Use (45)", (430, 580), 0.9)],
        [("Use", (270, 650), 0.95)],
    ]
    idx = {"i": 0}
    def fake_ocr(img):
        i = min(idx["i"], len(seq) - 1)
        idx["i"] += 1
        return seq[i]

    r = LiveStaminaRunner(
        cfg=StaminaConfig(threshold=3000),
        adb=FakeAdb(),
        read_all_fn=fake_ocr,
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    ).top_up_if_low()
    if not r["topped_up"] or r["stamina"] != 1200 or not swipes:
        print(f"FAIL LiveStaminaRunner: r={r} taps={taps} swipes={swipes}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
