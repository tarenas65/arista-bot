"""adb_client — Unified Windows/Linux/macOS ADB wrapper + BlueStacks instance discovery.

Replaces hardcoded `["adb", "-s", "127.0.0.1:5555", ...]` calls across the repo with:
  - Automatic ADB binary discovery (EVONY_ADB_PATH -> PATH -> BlueStacks HD-Adb.exe -> Platform-Tools)
  - Multi-instance device addressing (`127.0.0.1:<port>`)
  - BlueStacks 5 `bluestacks.conf` parser to discover all configured accounts/instances
  - Injectable subprocess runner so everything unit-tests cleanly offline without ADB.
"""

from __future__ import annotations

import os
import re
import shutil
import socket
import subprocess
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Optional

import cv2
import numpy as np

DEFAULT_BLUESTACKS_CONF = r"C:\ProgramData\BlueStacks_nxt\bluestacks.conf"

_ADB_CANDIDATES = (
    r"C:\Program Files\BlueStacks_nxt\HD-Adb.exe",
    r"C:\Program Files (x86)\BlueStacks_nxt\HD-Adb.exe",
    r"C:\platform-tools\adb.exe",
    r"C:\Android\platform-tools\adb.exe",
)

_CACHED_ADB_BIN: Optional[str] = None
CONNECT_CACHE_TTL_S = 60.0
_CACHE_LOCK = threading.Lock()
_CONNECTED_CACHE: dict[str, float] = {}
_SCREEN_SIZE_CACHE: dict[str, tuple[int, int]] = {}
_CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0) if os.name == "nt" else 0


def invalidate_device_cache(device: str) -> None:
    """Clear cached connection state for a device after an ADB error."""
    with _CACHE_LOCK:
        _CONNECTED_CACHE.pop(device, None)


def find_adb(env: Optional[dict] = None, which_fn: Callable = shutil.which,
             exists_fn: Callable = os.path.isfile) -> str:
    """Resolve the ADB executable path. Falls back to 'adb' if none is found."""
    global _CACHED_ADB_BIN
    env_map = env if env is not None else os.environ
    explicit = env_map.get("EVONY_ADB_PATH", "").strip()
    if explicit:
        return explicit
    if env is None and _CACHED_ADB_BIN:
        return _CACHED_ADB_BIN
    found = which_fn("adb")
    if found:
        if env is None:
            _CACHED_ADB_BIN = found
        return found
    local_app = env_map.get("LOCALAPPDATA", "")
    extra = []
    if local_app:
        extra.append(os.path.join(local_app, "Android", "Sdk", "platform-tools", "adb.exe"))
    for cand in (*_ADB_CANDIDATES, *extra):
        if exists_fn(cand):
            if env is None:
                _CACHED_ADB_BIN = cand
            return cand
    return "adb"


@dataclass
class BlueStacksInstance:
    instance_id: str
    display_name: str
    adb_port: int
    width: int = 540
    height: int = 960
    dpi: int = 160
    online: Optional[bool] = None

    @property
    def device(self) -> str:
        return f"127.0.0.1:{self.adb_port}"


_BS_KEY_RE = re.compile(r'^bst\.instance\.([^.]+)\.([^=]+)="?(.*?)"?$')


def parse_bluestacks_conf_text(text: str) -> list[BlueStacksInstance]:
    """Parse BlueStacks 5 bluestacks.conf content into BlueStacksInstance records."""
    raw: dict[str, dict[str, str]] = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        m = _BS_KEY_RE.match(line)
        if not m:
            continue
        inst_id, key, val = m.group(1), m.group(2), m.group(3)
        raw.setdefault(inst_id, {})[key] = val

    instances: list[BlueStacksInstance] = []
    for inst_id, kv in raw.items():
        port_s = kv.get("status.adb_port") or kv.get("adb_port") or ""
        if not port_s.isdigit():
            continue
        port = int(port_s)
        name = kv.get("display_name") or inst_id
        w = int(kv["fb_width"]) if kv.get("fb_width", "").isdigit() else 540
        h = int(kv["fb_height"]) if kv.get("fb_height", "").isdigit() else 960
        dpi = int(kv["dpi"]) if kv.get("dpi", "").isdigit() else 160
        instances.append(BlueStacksInstance(
            instance_id=inst_id,
            display_name=name,
            adb_port=port,
            width=w,
            height=h,
            dpi=dpi,
        ))
    instances.sort(key=lambda i: i.adb_port)
    return instances


def is_port_open(port: int, host: str = "127.0.0.1", timeout: float = 0.25) -> bool:
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def discover_bluestacks(conf_path: Optional[str] = None,
                        check_online: bool = False) -> list[BlueStacksInstance]:
    """Read BlueStacks config and optionally probe which ADB ports are listening."""
    path = Path(conf_path or os.environ.get("BLUESTACKS_CONF", DEFAULT_BLUESTACKS_CONF))
    if not path.is_file():
        return []
    text = path.read_text(encoding="utf-8", errors="replace")
    instances = parse_bluestacks_conf_text(text)
    if check_online:
        for inst in instances:
            inst.online = is_port_open(inst.adb_port)
    return instances


class AdbClient:
    """Per-device ADB client supporting multiple BlueStacks instances cleanly."""

    def __init__(self, device: str = "127.0.0.1:5555",
                 adb_bin: Optional[str] = None,
                 runner: Optional[Callable] = None):
        self.device = device
        self.adb_bin = adb_bin or find_adb()
        self._is_default_runner = runner is None
        self._runner = runner or subprocess.run

    def _cmd(self, *args: str) -> list[str]:
        return [self.adb_bin, "-s", self.device, *map(str, args)]

    def _exec(self, cmd: list[str], timeout: float, text: bool):
        kw = {"capture_output": True, "text": text, "timeout": timeout}
        if self._is_default_runner and _CREATE_NO_WINDOW:
            kw["creationflags"] = _CREATE_NO_WINDOW
        return self._runner(cmd, **kw)

    def run(self, *args: str, timeout: float = 10.0, text: bool = False):
        try:
            res = self._exec(self._cmd(*args), timeout=timeout, text=text)
        except Exception:
            if self._is_default_runner:
                invalidate_device_cache(self.device)
            raise
        if self._is_default_runner:
            rc = getattr(res, "returncode", 0)
            if rc == 0:
                with _CACHE_LOCK:
                    _CONNECTED_CACHE[self.device] = time.monotonic()
            else:
                invalidate_device_cache(self.device)
        return res

    def connect(self, timeout: float = 12.0) -> str:
        """Connect the ADB daemon to this TCP device (does not pass -s)."""
        res = self._exec([self.adb_bin, "connect", self.device], timeout=timeout, text=True)
        out = (res.stdout or "").strip()
        if self._is_default_runner:
            low = out.lower()
            if "connected" in low and "cannot" not in low and "unable" not in low and "failed" not in low:
                with _CACHE_LOCK:
                    _CONNECTED_CACHE[self.device] = time.monotonic()
            else:
                invalidate_device_cache(self.device)
        return out

    def ensure_connected(self, timeout: float = 12.0, force: bool = False) -> str:
        """Connect only if this device is not already in the fresh connection cache."""
        if not force and self._is_default_runner:
            with _CACHE_LOCK:
                ts = _CONNECTED_CACHE.get(self.device)
            if ts is not None and (time.monotonic() - ts) < CONNECT_CACHE_TTL_S:
                return f"already connected to {self.device}"
        return self.connect(timeout=timeout)

    def shell(self, *args: str, timeout: float = 10.0) -> str:
        res = self.run("shell", *args, timeout=timeout, text=True)
        return (res.stdout or "").strip()

    def exec_out(self, *args: str, timeout: float = 10.0) -> bytes:
        res = self.run("exec-out", *args, timeout=timeout, text=False)
        return res.stdout or b""

    def tap(self, x: int, y: int) -> None:
        self.shell("input", "tap", str(int(x)), str(int(y)))

    def swipe(self, x0: int, y0: int, x1: int, y1: int, dur_ms: int = 300) -> None:
        self.shell("input", "swipe", str(int(x0)), str(int(y0)),
                   str(int(x1)), str(int(y1)), str(int(dur_ms)))

    def back(self) -> None:
        self.shell("input", "keyevent", "4")

    def pidof(self, pkg: str) -> bool:
        return bool(self.shell("pidof", pkg))

    def current_focus(self) -> str:
        out = self.shell("dumpsys", "window")
        for line in out.splitlines():
            if "mCurrentFocus" in line:
                return line.strip()
        return ""

    def launch_app(self, pkg: str) -> None:
        self.shell("monkey", "-p", pkg, "-c", "android.intent.category.LAUNCHER", "1")

    def screen_size(self, use_cache: bool = True) -> Optional[tuple[int, int]]:
        if use_cache and self._is_default_runner:
            with _CACHE_LOCK:
                cached = _SCREEN_SIZE_CACHE.get(self.device)
            if cached is not None:
                return cached
        out = self.shell("wm", "size")
        m = re.search(r"(\d+)x(\d+)", out)
        sz = (int(m.group(1)), int(m.group(2))) if m else None
        if sz and self._is_default_runner:
            with _CACHE_LOCK:
                _SCREEN_SIZE_CACHE[self.device] = sz
        return sz

    def probe_status(self, pkg: str) -> tuple[bool, Optional[tuple[int, int]]]:
        """Batched pidof + cached wm size in a single shell call."""
        cached_sz = None
        if self._is_default_runner:
            with _CACHE_LOCK:
                cached_sz = _SCREEN_SIZE_CACHE.get(self.device)
        if cached_sz is not None:
            return self.pidof(pkg), cached_sz
        out = self.shell(f"pidof {pkg}; echo __SZ__; wm size")
        pid_part, _, sz_part = out.partition("__SZ__")
        evony_up = bool(pid_part.strip())
        m = re.search(r"(\d+)x(\d+)", sz_part)
        sz = (int(m.group(1)), int(m.group(2))) if m else None
        if sz and self._is_default_runner:
            with _CACHE_LOCK:
                _SCREEN_SIZE_CACHE[self.device] = sz
        return evony_up, sz

    def screencap_raw(self) -> Optional[np.ndarray]:
        raw = self.exec_out("screencap")
        if len(raw) < 16:
            return None
        w = int.from_bytes(raw[0:4], "little")
        h = int.from_bytes(raw[4:8], "little")
        need = w * h * 4
        if w <= 0 or h <= 0 or len(raw) < need:
            return None
        px = np.frombuffer(raw[-need:], np.uint8).reshape(h, w, 4)
        return cv2.cvtColor(px, cv2.COLOR_RGBA2BGR)

    def screencap_png(self) -> Optional[np.ndarray]:
        raw = self.exec_out("screencap", "-p")
        if not raw:
            return None
        return cv2.imdecode(np.frombuffer(raw, np.uint8), cv2.IMREAD_COLOR)

    def screencap(self, method: str = "raw") -> Optional[np.ndarray]:
        if method == "raw":
            img = self.screencap_raw()
            if img is not None:
                return img
        return self.screencap_png()


def _selftest() -> bool:
    ok = True

    # 1) find_adb prefers EVONY_ADB_PATH, then PATH, then BlueStacks HD-Adb.exe
    p1 = find_adb(env={"EVONY_ADB_PATH": r"C:\custom\adb.exe"},
                  which_fn=lambda _: None, exists_fn=lambda _: False)
    p2 = find_adb(env={}, which_fn=lambda _: r"C:\tools\adb.exe", exists_fn=lambda _: False)
    p3 = find_adb(env={}, which_fn=lambda _: None,
                  exists_fn=lambda p: p.endswith("HD-Adb.exe"))
    if p1 != r"C:\custom\adb.exe" or p2 != r"C:\tools\adb.exe" or not p3.endswith("HD-Adb.exe"):
        print(f"FAIL find_adb: p1={p1} p2={p2} p3={p3}")
        ok = False

    # 2) parse_bluestacks_conf_text parses multi-instance config cleanly
    sample_conf = '''
bst.enable_adb_access="1"
bst.instance.Pie64.display_name="TOMAS R3"
bst.instance.Pie64.status.adb_port="5555"
bst.instance.Pie64.fb_width="540"
bst.instance.Pie64.fb_height="960"
bst.instance.Pie64.dpi="160"
bst.instance.Pie64_9.display_name="TOM FARM"
bst.instance.Pie64_9.status.adb_port="5645"
bst.instance.Pie64_9.fb_width="540"
bst.instance.Pie64_9.fb_height="960"
bst.instance.Pie64_9.dpi="160"
'''
    insts = parse_bluestacks_conf_text(sample_conf)
    if len(insts) != 2 or insts[0].display_name != "TOMAS R3" or insts[1].device != "127.0.0.1:5645":
        print(f"FAIL parse_bluestacks_conf_text: {insts}")
        ok = False

    # 3) AdbClient uses injected runner with resolved adb_bin and device
    calls = []

    class FakeRes:
        def __init__(self, stdout):
            self.stdout = stdout

    def fake_runner(cmd, **kw):
        calls.append(cmd)
        if "wm" in cmd:
            return FakeRes("Physical size: 540x960\n")
        if "pidof" in cmd:
            return FakeRes("12345\n")
        return FakeRes("")

    cli = AdbClient("127.0.0.1:5645", adb_bin=r"C:\BS\HD-Adb.exe", runner=fake_runner)
    sz = cli.screen_size()
    running = cli.pidof("com.topgamesinc.evony")
    cli.tap(270, 480)
    if sz != (540, 960) or not running or calls[-1] != [r"C:\BS\HD-Adb.exe", "-s", "127.0.0.1:5645", "shell", "input", "tap", "270", "480"]:
        print(f"FAIL AdbClient: sz={sz} running={running} calls={calls}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
