#!/usr/bin/env python3
"""ocr_daemon.py — Persistent single-process RapidOCR JSON-lines worker for Rust.

Loads RapidOCR ONNX models ONCE (intra_op_num_threads=2, inter_op_num_threads=1)
and reads newline-delimited JSON requests on stdin:
  {"path": "C:/.../frame.jpg", "box": [x1, y1, x2, y2] | null}
Writes one JSON line on stdout:
  {"ok": true, "tokens": [["text", [cx, cy], conf], ...]}
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import cv2
from rapidocr_onnxruntime import RapidOCR


def main() -> int:
    engine = RapidOCR(
        use_angle_cls=False,
        det_limit_side_len=640,
        intra_op_num_threads=2,
        inter_op_num_threads=1,
    )
    print(json.dumps({"ready": True}), flush=True)

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            path = req.get("path", "")
            box = req.get("box")
            img = cv2.imread(path)
            if img is None:
                print(json.dumps({"ok": False, "error": "cannot read image", "tokens": []}), flush=True)
                continue
            ox, oy = 0, 0
            if box and len(box) == 4:
                x1, y1, x2, y2 = [int(v) for v in box]
                h, w = img.shape[:2]
                x1, y1 = max(0, x1), max(0, y1)
                x2, y2 = min(w, x2), min(h, y2)
                ox, oy = x1, y1
                img = img[y1:y2, x1:x2]
            res, _ = engine(img)
            tokens = []
            for pts, txt, conf in (res or []):
                cx = int((pts[0][0] + pts[2][0]) / 2) + ox
                cy = int((pts[0][1] + pts[2][1]) / 2) + oy
                tokens.append([str(txt), [cx, cy], float(conf)])
            print(json.dumps({"ok": True, "tokens": tokens}), flush=True)
        except Exception as exc:
            print(json.dumps({"ok": False, "error": str(exc), "tokens": []}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
