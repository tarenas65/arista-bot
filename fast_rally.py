"""fast_rally — High-speed multi-account farm rally auto-joiner (Pandora/Panda Games parity).

Improvements over legacy single-account `live_rally.py`:
  - Multi-instance safe: every runner binds to its own `AdbClient(device)` + `Humanizer`
  - Resolution-independent: scales all boxes/buttons dynamically (native 540x960 support)
  - Bilingual OCR (English + Spanish `es-ES`): 'Join'/'Unirse', 'Joined'/'Unido',
    'March'/'Marchar', 'Preset'/'Preajuste'
  - ~3-4x faster OCR by cropping only the right-side action strip of the Monster War list
  - Supports selecting a saved farm preset slot (e.g. 1 T1 Cav + general) before marching
  - Strictly gem-safe and disconnect-safe: stops immediately if disconnect popup is seen.
"""

from __future__ import annotations

import time
from dataclasses import dataclass
from typing import Callable, Optional

import adb_client
import i18n_ocr
import ocr_read
import scale_ui
import screen_fsm

# Reference coordinates at 1080x1920 (automatically scaled to 540x960 or any frame size)
# Strictly above the bottom Auto-Join bar (y ~ 1750..1880) so Auto-Join is never tapped as Join
RALLY_BUTTON_STRIP_BOX = (740, 200, 1080, 1650)
WAR_HEADER_BOX = (80, 30, 1000, 260)
MARCH_SETUP_BOX = (0, 1320, 1080, 1920)
MARCH_BTN_REF = (810, 1830)
POPUP_TOP_X_REF = (1016, 48)
MODAL_CLOSE_X_REF = (955, 405)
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


@dataclass
class FastRallyConfig:
    device: str = "127.0.0.1:5555"
    max_marches: int = 5
    preset_slot: Optional[int] = 1     # 1..8, or None to use game's default pre-filled preset
    settle_s: float = 0.45
    post_march_s: float = 0.35


def parse_war_buttons(ocr_tokens, frame_wh: tuple[int, int]) -> list[dict]:
    """Parse right-column Join/Joined buttons (EN + ES) strictly above the bottom Auto-Join bar."""
    min_x = scale_ui.scale_x(760, frame_wh)
    min_y = scale_ui.scale_y(200, frame_wh)
    max_y = scale_ui.scale_y(1640, frame_wh)
    out = []
    for txt, (cx, cy), conf in (ocr_tokens or []):
        if conf < 0.5 or cx < min_x or cy < min_y or cy > max_y:
            continue
        if i18n_ocr.has_any(txt, "auto_join"):
            continue
        if i18n_ocr.is_exact_any(txt, "join"):
            out.append({"status": "joinable", "join_xy": (cx, cy)})
        elif i18n_ocr.has_any(txt, "joined"):
            out.append({"status": "joined", "join_xy": None})
    out.sort(key=lambda r: r["join_xy"][1] if r["join_xy"] else 0)
    return out


class FastRallyRunner:
    """Per-account fast rally joiner with injectable I/O for offline testing."""

    def __init__(self, cfg: Optional[FastRallyConfig] = None,
                 adb: Optional[adb_client.AdbClient] = None,
                 read_all_fn: Optional[Callable] = None,
                 is_disconnect_fn: Optional[Callable] = None,
                 sleep_fn: Callable[[float], None] = time.sleep):
        self.cfg = cfg or FastRallyConfig()
        self.adb = adb or adb_client.AdbClient(self.cfg.device)
        self.read_all = read_all_fn or ocr_read.read_all
        self.is_disconnect = is_disconnect_fn or screen_fsm.is_disconnect
        self.sleep = sleep_fn
        self._last_city: Optional[tuple] = None

    def _cap(self):
        return self.adb.screencap()

    def _tap(self, x: int, y: int, delay: Optional[float] = None) -> None:
        self.adb.tap(int(x), int(y))
        self.sleep(self.cfg.settle_s if delay is None else delay)

    def _ocr(self, img, box=None):
        if box is None:
            return self.read_all(img)
        try:
            return self.read_all(img, box=box)
        except TypeError:
            return self.read_all(img)

    def _back(self, delay: float = 0.7) -> None:
        if hasattr(self.adb, "back"):
            self.adb.back()
        elif hasattr(self.adb, "shell"):
            self.adb.shell("input", "keyevent", "4")
        self.sleep(delay)

    def dismiss_popup(self, img, toks=None) -> bool:
        """Safely dismiss Rally Monthly Card / purchase / exit dialogs (never taps Buy/Quit)."""
        import nav
        if img is None:
            return False
        wh = scale_ui.frame_size(img)
        if toks is None:
            toks = self._ocr(img)
        low = i18n_ocr.join_tokens(toks)
        if i18n_ocr.has_any(low, "exit_game"):
            cx, cy = i18n_ocr.find_token(toks, "cancel") or scale_ui.scale_point(nav.EXIT_CANCEL, wh)
            self._tap(cx, cy, delay=0.6)
            return True
        if not (i18n_ocr.is_monthly_card(low) or i18n_ocr.has_any(low, "sale_words")):
            return False
        # 1) Android Back closes Rally Monthly Card / Store modals without risking Buy
        self._back(delay=0.7)
        img2 = self._cap()
        if img2 is None:
            return True
        low2 = i18n_ocr.join_tokens(self._ocr(img2))
        if not (i18n_ocr.is_monthly_card(low2) or i18n_ocr.has_any(low2, "sale_words")):
            return True
        # 2) Top-right close X fallback (never Buy)
        x1, y1 = scale_ui.scale_point(POPUP_TOP_X_REF, wh)
        self._tap(x1, y1, delay=0.6)
        img3 = self._cap()
        if img3 is None:
            return True
        low3 = i18n_ocr.join_tokens(self._ocr(img3))
        if i18n_ocr.is_monthly_card(low3) or i18n_ocr.has_any(low3, "sale_words"):
            mx, my = scale_ui.scale_point(MODAL_CLOSE_X_REF, wh)
            self._tap(mx, my, delay=0.45)
            bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
            self._tap(bx, by, delay=0.55)
        return True

    def on_war_screen(self, img) -> bool:
        if img is None:
            return False
        wh = scale_ui.frame_size(img)
        hdr = self._ocr(img, scale_ui.scale_box(WAR_HEADER_BOX, wh))
        low = i18n_ocr.join_tokens(hdr)
        if i18n_ocr.is_monthly_card(low):
            return False
        return i18n_ocr.has_any(low, "alliance_war") or i18n_ocr.has_any(low, "war_sub")

    def ensure_city(self, tries: int = 6) -> bool:
        """Safely back out of City Buff / Rally Monthly Card / menus to the bare City view."""
        import nav
        self._last_city = None
        for attempt in range(tries):
            img = self._cap()
            if img is None or self.is_disconnect(img):
                return False
            wh = scale_ui.frame_size(img)
            if screen_fsm._match(img, "exit_dialog")[0] >= 0.85:
                cx, cy = scale_ui.scale_point(nav.EXIT_CANCEL, wh)
                self._tap(cx, cy, delay=0.6)
                continue
            toks = self._ocr(img)
            if self.dismiss_popup(img, toks):
                continue
            if nav.is_city(toks):
                self._last_city = (img, toks)
                return True
            if nav.is_worldmap(toks):
                gx, gy = scale_ui.scale_point(nav.CITY_GLOBE, wh)
                self._tap(gx, gy, delay=1.1)
                continue
            if attempt % 2 == 0:
                bx, by = scale_ui.scale_point(nav.BACK_ARROW, wh)
                self._tap(bx, by, delay=0.8)
            else:
                self._back(delay=0.8)
        img = self._cap()
        if img is None:
            return False
        toks = self._ocr(img)
        if nav.is_city(toks):
            self._last_city = (img, toks)
            return True
        return False

    def open_monster_war(self, tries: int = 3) -> bool:
        """Navigate from any screen -> City -> Alliance -> Alliance War (gem-safe, 540x960)."""
        import nav
        for _ in range(tries):
            img = self._cap()
            if img is None or self.is_disconnect(img):
                return False
            if self.on_war_screen(img):
                return True
            # Single full-frame OCR: check Alliance War button OR already on City
            toks_now = self._ocr(img)
            direct_war = i18n_ocr.find_token(toks_now, "alliance_war")
            if direct_war:
                self._tap(direct_war[0], direct_war[1], delay=1.1)
                if self.on_war_screen(self._cap()):
                    return True
                continue
            if nav.is_city(toks_now):
                city_img, city_toks = img, toks_now
            else:
                if not self.ensure_city(tries=4):
                    continue
                if self._last_city is not None:
                    city_img, city_toks = self._last_city
                else:
                    city_img = self._cap()
                    if city_img is None or self.is_disconnect(city_img):
                        return False
                    city_toks = self._ocr(city_img)
            wh = scale_ui.frame_size(city_img)
            ally = i18n_ocr.find_token(
                city_toks, "alliance",
                xmin=scale_ui.scale_x(720, wh),
                ymin=scale_ui.scale_y(1320, wh),
            )
            if not ally:
                continue
            self._tap(ally[0], ally[1] - scale_ui.scale_y(10, wh), delay=1.1)
            img2 = self._cap()
            if img2 is None or self.is_disconnect(img2):
                return False
            war = i18n_ocr.find_token(self._ocr(img2), "alliance_war")
            if not war:
                continue
            self._tap(war[0], war[1], delay=1.1)
            if self.on_war_screen(self._cap()):
                return True
        return False

    def read_joinable(self, img) -> list[dict]:
        if img is None:
            return []
        wh = scale_ui.frame_size(img)
        strip = scale_ui.scale_box(RALLY_BUTTON_STRIP_BOX, wh)
        toks = self._ocr(img, strip)
        return [r for r in parse_war_buttons(toks, wh) if r["status"] == "joinable"]

    def join_one(self, join_xy: tuple[int, int]) -> bool:
        """Tap Join -> optionally select saved preset -> tap March."""
        self._tap(join_xy[0], join_xy[1])
        img = self._cap()
        if img is None or self.is_disconnect(img):
            return False
        wh = scale_ui.frame_size(img)
        toks = self._ocr(img, scale_ui.scale_box(MARCH_SETUP_BOX, wh))
        low = i18n_ocr.join_tokens(toks)
        on_setup = (
            (i18n_ocr.has_any(low, "march") or i18n_ocr.has_any(low, "preset"))
            and not i18n_ocr.is_monthly_card(low)
            and not i18n_ocr.has_any(low, "auto_join")
        )
        if not on_setup:
            self.dismiss_popup(img)
            return False

        if self.cfg.preset_slot in PRESET_SLOTS_REF:
            px, py = scale_ui.scale_point(PRESET_SLOTS_REF[self.cfg.preset_slot], wh)
            self._tap(px, py, delay=0.25)

        march_xy = (
            i18n_ocr.find_token(toks, "march", exact=True)
            or scale_ui.scale_point(MARCH_BTN_REF, wh)
        )
        self._tap(march_xy[0], march_xy[1], delay=self.cfg.post_march_s)
        return True

    def join_cycle(self) -> dict:
        """Join up to `cfg.max_marches` rallies on the current Monster War screen."""
        joined = 0
        for _ in range(self.cfg.max_marches):
            img = self._cap()
            if img is None:
                break
            if self.is_disconnect(img):
                return {"rallies_joined": joined, "disconnected": True}
            joinable = self.read_joinable(img)
            if not joinable:
                break
            if self.join_one(joinable[0]["join_xy"]):
                joined += 1
        return {"rallies_joined": joined, "disconnected": False}


def _selftest() -> bool:
    import numpy as np
    ok = True

    # 1) Spanish 540x960 war list parses Join/Joined cleanly and ignores left column
    frame_540 = np.zeros((960, 540, 3), np.uint8)
    es_tokens = [
        ("Unirse", (430, 360), 0.92),
        ("Unido", (430, 500), 0.90),
        ("Unirse", (430, 220), 0.95),
        ("Unirse", (430, 910), 0.95),   # bottom Auto-Join bar (> 820) -> ignored
        ("Unirse", (120, 220), 0.95),   # left column noise -> ignored (< 380)
    ]
    parsed = parse_war_buttons(es_tokens, (540, 960))
    joinable = [r for r in parsed if r["status"] == "joinable"]
    if len(joinable) != 2 or joinable[0]["join_xy"] != (430, 220):
        print(f"FAIL 540x960 ES parse_war_buttons: {parsed}")
        ok = False

    # 2) Full join_cycle on mocked 540x960 frames: joins 1 rally using preset 1 -> March
    taps = []

    class FakeAdb:
        def __init__(self):
            self.step = 0
        def screencap(self):
            self.step += 1
            return frame_540
        def tap(self, x, y):
            taps.append((x, y))

    ocr_seq = [
        [("Unirse", (430, 220), 0.95)],                                  # war strip: 1 joinable
        [("Preajuste", (100, 820), 0.9), ("Marchar", (405, 915), 0.95)], # march setup
        [("Unido", (430, 220), 0.95)],                                   # war strip: now joined
    ]
    idx = {"i": 0}

    def fake_ocr(img, box=None):
        i = min(idx["i"], len(ocr_seq) - 1)
        idx["i"] += 1
        return ocr_seq[i]

    runner = FastRallyRunner(
        cfg=FastRallyConfig(device="127.0.0.1:5645", max_marches=5, preset_slot=1),
        adb=FakeAdb(),
        read_all_fn=fake_ocr,
        is_disconnect_fn=lambda img: False,
        sleep_fn=lambda s: None,
    )
    res = runner.join_cycle()
    if res != {"rallies_joined": 1, "disconnected": False}:
        print(f"FAIL join_cycle result: {res}")
        ok = False
    # Expect: tap Join (430, 220), tap Preset 1 scaled (50, 850), tap March (405, 915)
    if taps != [(430, 220), (50, 850), (405, 915)]:
        print(f"FAIL join_cycle taps: {taps}")
        ok = False

    # 3) Disconnect guard stops immediately with zero taps
    taps.clear()
    runner_disc = FastRallyRunner(
        adb=FakeAdb(),
        read_all_fn=lambda img, box=None: [],
        is_disconnect_fn=lambda img: True,
        sleep_fn=lambda s: None,
    )
    res_d = runner_disc.join_cycle()
    if not res_d["disconnected"] or taps:
        print(f"FAIL disconnect guard: res={res_d} taps={taps}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
