"""live_shield — Real multi-account Auto-Shield (Truce Agreement) for Windows 540x960.

Flow (gem-safe, resolution-scaled, EN + ES OCR):
  1. Opens City Buff (or reuses it if already on City Buff).
  2. Reads remaining Truce Agreement duration (e.g. '2d 17:31', '14:35:41').
  3. Only if remaining hours < `renew_below_hours`:
     - Taps 'Truce Agreement' row
     - Finds the desired duration ('8 Hour' / '24 Hour' / '3 Day') with an OWNED
       green 'Use' button (never 'Buy' / gems!)
     - Taps 'Use' and confirms only if an owned-item dialog appears.
  4. Returns safely to City via top-left back arrow.
"""

from __future__ import annotations

import re
import time
from dataclasses import dataclass
from typing import Callable, Optional

import adb_client
import i18n_ocr
import nav
import ocr_read
import scale_ui
import screen_fsm

# Reference 1080x1920 coordinates
CITY_BUFF_ICON_REF = (74, 290)      # shield/buff icon on top-left of City HUD
TRUCE_ROW_REF = (540, 340)          # Truce Agreement row inside City Buff

_SHIELD_RE = re.compile(r"\b(?:\d+d\s*\d{1,2}:\d{2}|\d{1,2}:\d{2}:\d{2})\b")

_DURATION_TOKENS = {
    8: ("8 hour", "8hour", "8 horas", "8h"),
    24: ("24 hour", "24hour", "24 horas", "24h"),
    72: ("3 day", "3day", "3 dias", "3d"),
}


@dataclass
class ShieldConfig:
    device: str = "127.0.0.1:5555"
    renew_below_hours: float = 2.0
    duration_hours: int = 24          # 8 | 24 | 72
    settle_s: float = 0.8


def parse_shield_hours(shield_str: Optional[str]) -> Optional[float]:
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


def extract_shield_text(ocr_tokens) -> Optional[str]:
    for txt, _, cf in (ocr_tokens or []):
        if cf < 0.5:
            continue
        m = _SHIELD_RE.search(str(txt))
        if m:
            return m.group(0)
    return None


def find_owned_use_for_duration(ocr_tokens, duration_hours: int,
                                frame_wh: tuple[int, int]) -> Optional[tuple[int, int]]:
    """Find the right-side 'Use' button aligned with the chosen Truce Agreement duration.
    GEM-SAFE: ignores 'Buy' / gem-priced buttons."""
    wanted = _DURATION_TOKENS.get(duration_hours, _DURATION_TOKENS[24])
    row_y = None
    for txt, (cx, cy), cf in (ocr_tokens or []):
        if cf < 0.45:
            continue
        norm = i18n_ocr.normalize(txt)
        flat = norm.replace(" ", "")
        if any(w in norm or w.replace(" ", "") in flat for w in wanted):
            row_y = cy
            break
    if row_y is None:
        return None
    min_x = scale_ui.scale_x(700, frame_wh)
    y_tol = scale_ui.scale_y(110, frame_wh)
    for txt, (cx, cy), cf in (ocr_tokens or []):
        if cf < 0.45 or cx < min_x or abs(cy - row_y) > y_tol:
            continue
        norm = i18n_ocr.normalize(txt)
        if "buy" in norm or "gem" in norm or "comprar" in norm:
            continue
        if i18n_ocr.has_any(norm, "use"):
            return (int(cx), int(cy))
    return None


class LiveShieldRunner:
    """Checks Truce Agreement and renews it using owned items only when below threshold."""

    def __init__(self, cfg: Optional[ShieldConfig] = None,
                 adb: Optional[adb_client.AdbClient] = None,
                 read_all_fn: Optional[Callable] = None,
                 is_disconnect_fn: Optional[Callable] = None,
                 sleep_fn: Callable[[float], None] = time.sleep):
        self.cfg = cfg or ShieldConfig()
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

    def _on_city_buff(self, toks) -> bool:
        low = i18n_ocr.join_tokens(toks)
        return i18n_ocr.has_any(low, "city_buff") or i18n_ocr.has_any(low, "truce_agreement")

    def open_city_buff(self) -> Optional[object]:
        img = self.adb.screencap()
        if img is None or self.is_disconnect(img):
            return None
        toks = self._ocr(img)
        if self._on_city_buff(toks):
            return img
        wh = scale_ui.frame_size(img)
        # Back out to city if needed, then tap the City Buff icon
        for _ in range(3):
            if nav.is_city(toks):
                break
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=0.7)
            img = self.adb.screencap()
            if img is None or self.is_disconnect(img):
                return None
            toks = self._ocr(img)
            if self._on_city_buff(toks):
                return img
        ix, iy = scale_ui.scale_point(CITY_BUFF_ICON_REF, wh)
        self._tap(ix, iy, delay=0.9)
        img2 = self.adb.screencap()
        if img2 is not None and self._on_city_buff(self._ocr(img2)):
            return img2
        return None

    def check_and_renew(self) -> dict:
        """Read current shield; renew with owned item only if below `renew_below_hours`."""
        img = self.open_city_buff()
        if img is None:
            return {"ok": False, "renewed": False, "shield": None, "hours": None, "disconnected": False}
        if self.is_disconnect(img):
            return {"ok": False, "renewed": False, "shield": None, "hours": None, "disconnected": True}

        wh = scale_ui.frame_size(img)
        toks = self._ocr(img)
        sh_txt = extract_shield_text(toks)
        hours = parse_shield_hours(sh_txt)

        if hours is not None and hours >= self.cfg.renew_below_hours:
            return {"ok": True, "renewed": False, "shield": sh_txt, "hours": hours, "disconnected": False}

        # Shield is missing or below threshold -> tap Truce Agreement row
        truce_xy = i18n_ocr.find_token(toks, "truce_agreement") or scale_ui.scale_point(TRUCE_ROW_REF, wh)
        self._tap(truce_xy[0], truce_xy[1], delay=0.9)
        img2 = self.adb.screencap()
        if img2 is None or self.is_disconnect(img2):
            return {"ok": False, "renewed": False, "shield": sh_txt, "hours": hours, "disconnected": True}
        toks2 = self._ocr(img2)
        use_xy = find_owned_use_for_duration(toks2, self.cfg.duration_hours, wh)
        if not use_xy:
            # No owned shield item for this duration — NEVER buy with gems
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=0.6)
            return {"ok": True, "renewed": False, "shield": sh_txt, "hours": hours, "reason": "no_owned_item", "disconnected": False}

        self._tap(use_xy[0], use_xy[1], delay=0.9)
        # Re-read shield timer after applying
        img3 = self.adb.screencap()
        new_sh = extract_shield_text(self._ocr(img3)) if img3 is not None else sh_txt
        return {
            "ok": True,
            "renewed": True,
            "shield": new_sh,
            "hours": parse_shield_hours(new_sh),
            "disconnected": False,
        }


def _selftest() -> bool:
    import numpy as np
    ok = True

    ok &= abs((parse_shield_hours("2d 17:30") or 0) - 65.5) < 0.01
    ok &= abs((parse_shield_hours("01:30:00") or 0) - 1.5) < 0.01

    frame_540 = np.zeros((960, 540, 3), np.uint8)
    taps = []

    class FakeAdb:
        def screencap(self): return frame_540
        def tap(self, x, y): taps.append((x, y))

    # 1) Shield above threshold (14h >= 2h) -> zero taps!
    r1 = LiveShieldRunner(
        cfg=ShieldConfig(renew_below_hours=2.0, duration_hours=24),
        adb=FakeAdb(),
        read_all_fn=lambda img: [("City Buff", (270, 40), 0.9), ("TruceAgreement", (200, 170), 0.9), ("14:35:41", (200, 210), 0.9)],
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    ).check_and_renew()
    if r1["renewed"] or taps:
        print(f"FAIL high shield should not tap: r1={r1} taps={taps}")
        ok = False

    # 2) Shield low (01:10:00 < 2h) -> taps TruceAgreement -> taps owned 24 Hour Use
    seq = [
        [("City Buff", (270, 40), 0.9), ("TruceAgreement", (200, 170), 0.9), ("01:10:00", (200, 210), 0.9)],
        [("City Buff", (270, 40), 0.9), ("TruceAgreement", (200, 170), 0.9), ("01:10:00", (200, 210), 0.9)],
        [("8 Hour Truce", (180, 300), 0.9), ("Buy 500", (420, 300), 0.9),
         ("24 Hour Truce", (180, 420), 0.9), ("Use", (420, 420), 0.95)],
        [("23:59:50", (200, 210), 0.9)],
    ]
    idx = {"i": 0}
    def fake_ocr(img):
        i = min(idx["i"], len(seq) - 1)
        idx["i"] += 1
        return seq[i]

    r2 = LiveShieldRunner(
        cfg=ShieldConfig(renew_below_hours=2.0, duration_hours=24),
        adb=FakeAdb(),
        read_all_fn=fake_ocr,
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    ).check_and_renew()
    if not r2["renewed"] or taps != [(200, 170), (420, 420)]:
        print(f"FAIL low shield renew: r2={r2} taps={taps}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
