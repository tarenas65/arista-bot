"""live_dailies — Real multi-account Alliance Help & Alliance Gifts (540x960, gem-safe).

Executes real Alliance Help ('Help All') and Alliance Gift claiming ('Claim All' / 'Claim')
inside the Alliance panel without ever tapping Buy / Gems / Quit.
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


@dataclass
class DailiesConfig:
    device: str = "127.0.0.1:5555"
    alliance_help: bool = True
    alliance_gifts: bool = True
    settle_s: float = 0.8


class LiveDailiesRunner:
    def __init__(self, cfg: Optional[DailiesConfig] = None,
                 adb: Optional[adb_client.AdbClient] = None,
                 read_all_fn: Optional[Callable] = None,
                 is_disconnect_fn: Optional[Callable] = None,
                 sleep_fn: Callable[[float], None] = time.sleep):
        self.cfg = cfg or DailiesConfig()
        self.adb = adb or adb_client.AdbClient(self.cfg.device)
        self.read_all = read_all_fn or ocr_read.read_all
        self.is_disconnect = is_disconnect_fn or screen_fsm.is_disconnect
        self.sleep = sleep_fn

    def _tap(self, x: int, y: int, delay: Optional[float] = None) -> None:
        self.adb.tap(int(x), int(y))
        self.sleep(self.cfg.settle_s if delay is None else delay)

    def _ocr(self, img):
        if self.read_all is ocr_read.read_all:
            return ocr_read.read_all(img, cache=True)
        return self.read_all(img)

    def _open_alliance_panel(self) -> Optional[object]:
        img = self.adb.screencap()
        if img is None or self.is_disconnect(img):
            return None
        toks = self._ocr(img)
        if i18n_ocr.find_token(toks, "alliance_war") or i18n_ocr.find_token(toks, "alliance_gift"):
            return img
        wh = scale_ui.frame_size(img)
        if nav.is_city(toks):
            ally = i18n_ocr.find_token(
                toks, "alliance",
                xmin=scale_ui.scale_x(720, wh),
                ymin=scale_ui.scale_y(1320, wh),
            )
            if ally:
                self._tap(ally[0], ally[1] - scale_ui.scale_y(10, wh), delay=1.0)
                return self.adb.screencap()
        return None

    def run_cycle(self) -> dict:
        out = {"helped": False, "gifts_claimed": False, "disconnected": False}
        img = self._open_alliance_panel()
        if img is None:
            return out
        if self.is_disconnect(img):
            out["disconnected"] = True
            return out
        wh = scale_ui.frame_size(img)
        toks = self._ocr(img)

        if self.cfg.alliance_help:
            help_xy = i18n_ocr.find_token(toks, "alliance_help")
            if help_xy:
                self._tap(help_xy[0], help_xy[1], delay=0.85)
                img_h = self.adb.screencap()
                if img_h is not None and not self.is_disconnect(img_h):
                    btn = i18n_ocr.find_token(self._ocr(img_h), "alliance_help", ymin=scale_ui.scale_y(1300, wh))
                    if btn:
                        self._tap(btn[0], btn[1], delay=0.6)
                        out["helped"] = True
                bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
                self._tap(bx, by, delay=0.7)

        if self.cfg.alliance_gifts:
            img2 = self.adb.screencap()
            if img2 is not None and not self.is_disconnect(img2):
                gift_xy = i18n_ocr.find_token(self._ocr(img2), "alliance_gift")
                if gift_xy:
                    self._tap(gift_xy[0], gift_xy[1], delay=0.85)
                    img_g = self.adb.screencap()
                    if img_g is not None and not self.is_disconnect(img_g):
                        claim_xy = i18n_ocr.find_token(self._ocr(img_g), "claim")
                        if claim_xy:
                            self._tap(claim_xy[0], claim_xy[1], delay=0.6)
                            out["gifts_claimed"] = True
                    bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
                    self._tap(bx, by, delay=0.7)

        return out


def _selftest() -> bool:
    import numpy as np
    ok = True
    frame_540 = np.zeros((960, 540, 3), np.uint8)
    taps = []

    class FakeAdb:
        def screencap(self): return frame_540
        def tap(self, x, y): taps.append((x, y))

    seq = [
        [("AllianceWar", (200, 300), 0.9), ("Help", (200, 420), 0.9), ("AllianceGift", (200, 520), 0.9)],
        [("AllianceWar", (200, 300), 0.9), ("Help", (200, 420), 0.9), ("AllianceGift", (200, 520), 0.9)],
        [("Help All", (270, 820), 0.95)],
        [("AllianceGift", (200, 520), 0.9)],
        [("Claim All", (400, 820), 0.95)],
    ]
    idx = {"i": 0}
    def fake_ocr(img):
        i = min(idx["i"], len(seq) - 1)
        idx["i"] += 1
        return seq[i]

    r = LiveDailiesRunner(
        adb=FakeAdb(),
        read_all_fn=fake_ocr,
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    ).run_cycle()
    if not (r["helped"] and r["gifts_claimed"]):
        print(f"FAIL LiveDailiesRunner: r={r} taps={taps}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
