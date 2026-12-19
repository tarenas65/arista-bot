"""scale_ui — Resolution-independent coordinate, crop-box, and template scaling.

All reference coordinates and PNG templates in murder-bot were captured at 1080x1920.
Multi-account BlueStacks instances on Windows run at 540x960 (0.5x scale) for CPU/RAM
efficiency. This module scales points, boxes, and OpenCV templates dynamically to match
any live frame resolution so safety detectors (disconnect, exit_dialog) and taps work
identically at 540x960, 720x1280, or 1080x1920.
"""

from __future__ import annotations

import cv2
import numpy as np

BASE_W = 1080
BASE_H = 1920

_TPL_CACHE: dict[tuple[int, int, int, int], np.ndarray] = {}


def frame_size(img) -> tuple[int, int]:
    """Return (width, height) for a numpy image, or (BASE_W, BASE_H) for mocks/None."""
    if img is None or not hasattr(img, "shape") or len(img.shape) < 2:
        return (BASE_W, BASE_H)
    h, w = img.shape[:2]
    return (int(w), int(h))


def scale_point(pt: tuple[int, int], frame_wh: tuple[int, int],
                base_wh: tuple[int, int] = (BASE_W, BASE_H)) -> tuple[int, int]:
    """Scale a reference (x, y) coordinate from base_wh to frame_wh."""
    fw, fh = frame_wh
    bw, bh = base_wh
    if (fw, fh) == (bw, bh):
        return (int(pt[0]), int(pt[1]))
    return (int(round(pt[0] * fw / bw)), int(round(pt[1] * fh / bh)))


def scale_x(x: int, frame_wh: tuple[int, int], base_w: int = BASE_W) -> int:
    fw = frame_wh[0]
    return int(x) if fw == base_w else int(round(x * fw / base_w))


def scale_y(y: int, frame_wh: tuple[int, int], base_h: int = BASE_H) -> int:
    fh = frame_wh[1]
    return int(y) if fh == base_h else int(round(y * fh / base_h))


def scale_box(box: tuple[int, int, int, int], frame_wh: tuple[int, int],
              base_wh: tuple[int, int] = (BASE_W, BASE_H)) -> tuple[int, int, int, int]:
    """Scale a reference (x1, y1, x2, y2) crop box from base_wh to frame_wh."""
    fw, fh = frame_wh
    bw, bh = base_wh
    if (fw, fh) == (bw, bh):
        return tuple(int(v) for v in box)
    x1, y1, x2, y2 = box
    return (
        max(0, int(round(x1 * fw / bw))),
        max(0, int(round(y1 * fh / bh))),
        min(fw, int(round(x2 * fw / bw))),
        min(fh, int(round(y2 * fh / bh))),
    )


def scale_template(tpl: np.ndarray, frame_wh: tuple[int, int],
                   base_wh: tuple[int, int] = (BASE_W, BASE_H)) -> np.ndarray:
    """Resize a 1080x1920 template to match frame_wh (e.g. 0.5x for 540x960)."""
    if tpl is None:
        return None
    fw, fh = frame_wh
    bw, bh = base_wh
    if (fw, fh) == (bw, bh):
        return tpl
    th, tw = tpl.shape[:2]
    nw = max(1, int(round(tw * fw / bw)))
    nh = max(1, int(round(th * fh / bh)))
    key = (id(tpl), nw, nh, tpl.shape[2] if tpl.ndim == 3 else 1)
    cached = _TPL_CACHE.get(key)
    if cached is not None:
        return cached
    interp = cv2.INTER_AREA if (nw < tw or nh < th) else cv2.INTER_CUBIC
    resized = cv2.resize(tpl, (nw, nh), interpolation=interp)
    if len(_TPL_CACHE) > 256:
        _TPL_CACHE.clear()
    _TPL_CACHE[key] = resized
    return resized


def _selftest() -> bool:
    ok = True

    # 1) 1080x1920 -> 540x960 is exact 0.5x
    if scale_point((1080, 1920), (540, 960)) != (540, 960):
        print("FAIL scale_point 0.5x")
        ok = False
    if scale_point((810, 1830), (540, 960)) != (405, 915):
        print("FAIL scale_point MARCH_XY")
        ok = False
    if scale_box((760, 1400, 1080, 1920), (540, 960)) != (380, 700, 540, 960):
        print("FAIL scale_box CITY_BOX")
        ok = False

    # 2) Template scaling makes an 865x114 template match inside a 540x960 frame!
    tpl = np.zeros((114, 865, 3), np.uint8)
    cv2.rectangle(tpl, (40, 20), (200, 90), (255, 255, 255), -1)
    scaled_tpl = scale_template(tpl, (540, 960))
    if scaled_tpl.shape[:2] != (57, 432):
        print(f"FAIL scale_template shape: {scaled_tpl.shape}")
        ok = False

    frame_540 = np.zeros((960, 540, 3), np.uint8)
    frame_540[400:400 + 57, 50:50 + 432] = scaled_tpl
    res = cv2.matchTemplate(frame_540, scaled_tpl, cv2.TM_CCOEFF_NORMED)
    score = float(cv2.minMaxLoc(res)[1])
    if score < 0.99:
        print(f"FAIL 540x960 template match score={score}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
