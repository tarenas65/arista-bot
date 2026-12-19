#!/usr/bin/env python3
"""ocr_daemon.py — Ultra-low-latency binary-piped RapidOCR worker for Rust.

Zero disk I/O, zero JPEG encode/decode on the hot path!
Binary stdin protocol (little-endian):
  Header (28 bytes): [u32 magic=0x4F435231] [u32 w] [u32 h] [i32 x1] [i32 y1] [i32 x2] [i32 y2]
  Body (w * h * 4 bytes): raw RGBA pixels directly from ADB TCP screencap
Stdout response:
  1 JSON line: {"ok": true, "ms": 42.1, "cached": false, "tokens": [["text", [cx, cy], conf], ...]}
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

MAGIC = 0x4F435231  # "OCR1"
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
    engine = RapidOCR(
        use_angle_cls=False,
        det_limit_side_len=480,
        rec_batch_num=12,
        intra_op_num_threads=2,
        inter_op_num_threads=1,
    )
    # Warm up ONNX runtime once so the first live frame is instant
    dummy = np.zeros((120, 240, 3), dtype=np.uint8)
    engine(dummy)

    cache: OrderedDict[bytes, list] = OrderedDict()
    stdin_bin = sys.stdin.buffer
    print(json.dumps({"ready": True}), flush=True)

    while True:
        hdr = read_exact(stdin_bin, HEADER_SIZE)
        if hdr is None:
            break
        magic, w, h, x1, y1, x2, y2 = struct.unpack(HEADER_FMT, hdr)
        if magic != MAGIC or w == 0 or h == 0:
            print(json.dumps({"ok": False, "error": "bad header", "tokens": []}), flush=True)
            break
        nbytes = w * h * 4
        raw = read_exact(stdin_bin, nbytes)
        if raw is None:
            break

        t0 = time.perf_counter()
        try:
            rgba = np.frombuffer(raw, dtype=np.uint8).reshape((h, w, 4))
            ox, oy = 0, 0
            if x2 > x1 and y2 > y1:
                cx1 = max(0, min(w - 1, x1))
                cy1 = max(0, min(h - 1, y1))
                cx2 = max(cx1 + 1, min(w, x2))
                cy2 = max(cy1 + 1, min(h, y2))
                ox, oy = cx1, cy1
                roi = rgba[cy1:cy2, cx1:cx2]
            else:
                roi = rgba

            # Fast 2x downsampled hash key (~0.05ms) to skip duplicate frames instantly
            key = blake2b(
                roi[::2, ::2, :3].tobytes() + struct.pack("<ii", ox, oy),
                digest_size=12,
            ).digest()
            hit = cache.get(key)
            if hit is not None:
                cache.move_to_end(key)
                ms = round((time.perf_counter() - t0) * 1000.0, 1)
                print(json.dumps({"ok": True, "ms": ms, "cached": True, "tokens": hit}), flush=True)
                continue

            bgr = cv2.cvtColor(roi, cv2.COLOR_RGBA2BGR)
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
