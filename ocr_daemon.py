#!/usr/bin/env python3
"""ocr_daemon.py — Ultra-low-latency binary-piped RapidOCR worker for Arista Bot.

Optimizations:
  - Zero disk I/O, zero JPEG encode/decode (raw RGBA binary pipe)
  - `det_limit_side_len=320` + `rec_batch_num=16` (~2x faster on 540x960)
  - Fast Status Strip mode (magic=0x4F435232 "OCR2"): stitches ONLY the top 42% (header,
    City Buff, Truce Agreement, Alliance War) + bottom 26% (Alliance/Mail/X:Y coords) into
    one compact frame -> skips the middle 32% of pure graphics while mapping coordinates back!
  - Fast 2x downsampled blake2b LRU cache (64 entries -> <0.3ms on unchanged screens)
"""

from __future__ import annotations

import json
import struct
import sys
import time
from collections import OrderedDict
from hashlib import blake2b

import cv2
import numpy as np
from rapidocr_onnxruntime import RapidOCR

MAGIC_FULL = 0x4F435231   # "OCR1": full frame or explicit [x1,y1,x2,y2] crop
MAGIC_HUD = 0x4F435232    # "OCR2": fast stitched top+bottom HUD/shield/status strip
HEADER_FMT = "<IIIiiii"
HEADER_SIZE = struct.calcsize(HEADER_FMT)
CACHE_MAX = 64


def read_exact(stream, n: int) -> bytes | None:
    buf = bytearray(n)
    mv = memoryview(buf)
    got = 0
    while got < n:
        chunk = stream.read(n - got)
        if not chunk:
            return None
        mv[got:got + len(chunk)] = chunk
        got += len(chunk)
    return bytes(buf)


def main() -> int:
    import onnxruntime as ort
    use_dml = "DmlExecutionProvider" in ort.get_available_providers()
    engine = RapidOCR(
        use_angle_cls=False,
        det_limit_side_len=320,
        rec_batch_num=16,
        det_use_dml=use_dml,
        rec_use_dml=use_dml,
        intra_op_num_threads=2,
        inter_op_num_threads=1,
    )
    # Warm up ONNX runtime once
    engine(np.zeros((160, 240, 3), dtype=np.uint8))

    cache: OrderedDict[bytes, list] = OrderedDict()
    stdin_bin = sys.stdin.buffer
    print(json.dumps({"ready": True, "gpu_dml": use_dml}), flush=True)

    while True:
        hdr = read_exact(stdin_bin, HEADER_SIZE)
        if hdr is None:
            break
        magic, w, h, x1, y1, x2, y2 = struct.unpack(HEADER_FMT, hdr)
        if magic not in (MAGIC_FULL, MAGIC_HUD) or w == 0 or h == 0:
            print(json.dumps({"ok": False, "error": "bad header", "tokens": []}), flush=True)
            break
        raw = read_exact(stdin_bin, w * h * 4)
        if raw is None:
            break

        t0 = time.perf_counter()
        try:
            rgba = np.frombuffer(raw, dtype=np.uint8).reshape((h, w, 4))

            if magic == MAGIC_HUD:
                # Top 42% (headers, City Buff, Truce Agreement, Disconnect) + Bottom 26% (Alliance/Mail/Coords)
                top_h = int(h * 0.42)
                bot_y = int(h * 0.74)
                stitched = np.vstack((rgba[:top_h, :, :3], rgba[bot_y:, :, :3]))
                key = blake2b(stitched[::3, ::3].tobytes() + b"H", digest_size=12).digest()
                hit = cache.get(key)
                if hit is not None:
                    cache.move_to_end(key)
                    ms = round((time.perf_counter() - t0) * 1000.0, 1)
                    print(json.dumps({"ok": True, "ms": ms, "cached": True, "tokens": hit}), flush=True)
                    continue

                bgr = cv2.cvtColor(stitched, cv2.COLOR_RGB2BGR)
                res, _ = engine(bgr)
                tokens = []
                for pts, txt, conf in (res or []):
                    cx = int((pts[0][0] + pts[2][0]) / 2)
                    cy_s = int((pts[0][1] + pts[2][1]) / 2)
                    cy = cy_s if cy_s < top_h else (cy_s - top_h + bot_y)
                    tokens.append([str(txt), [cx, cy], float(conf)])
            else:
                ox, oy = 0, 0
                if x2 > x1 and y2 > y1:
                    cx1 = max(0, min(w - 1, x1))
                    cy1 = max(0, min(h - 1, y1))
                    cx2 = max(cx1 + 1, min(w, x2))
                    cy2 = max(cy1 + 1, min(h, y2))
                    ox, oy = cx1, cy1
                    roi = rgba[cy1:cy2, cx1:cx2, :3]
                else:
                    roi = rgba[:, :, :3]

                key = blake2b(
                    roi[::3, ::3].tobytes() + struct.pack("<ii", ox, oy),
                    digest_size=12,
                ).digest()
                hit = cache.get(key)
                if hit is not None:
                    cache.move_to_end(key)
                    ms = round((time.perf_counter() - t0) * 1000.0, 1)
                    print(json.dumps({"ok": True, "ms": ms, "cached": True, "tokens": hit}), flush=True)
                    continue

                bgr = cv2.cvtColor(roi, cv2.COLOR_RGB2BGR)
                res, _ = engine(bgr)
                tokens = []
                for pts, txt, conf in (res or []):
                    cx = int((pts[0][0] + pts[2][0]) / 2) + ox
                    cy = int((pts[0][1] + pts[2][1]) / 2) + oy
                    tokens.append([str(txt), [cx, cy], float(conf)])

            cache[key] = tokens
            if len(cache) > CACHE_MAX:
                cache.popitem(last=False)

            ms = round((time.perf_counter() - t0) * 1000.0, 1)
            print(json.dumps({"ok": True, "ms": ms, "cached": False, "tokens": tokens}), flush=True)
        except Exception as exc:
            print(json.dumps({"ok": False, "error": str(exc), "tokens": []}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
