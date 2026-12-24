"""Windows console for the local Arista Bot instance."""
import ctypes as ct
from ctypes import wintypes as win
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import urllib.request


ROOT = Path(__file__).resolve().parent
KERNEL = ct.WinDLL("kernel32", use_last_error=True)


def api(name, result, *args):
    func = getattr(KERNEL, name)
    func.restype = result
    func.argtypes = args
    return func


class BasicLimits(ct.Structure):
    _fields_ = [
        ("process_time", ct.c_int64), ("job_time", ct.c_int64),
        ("flags", win.DWORD), ("min_ws", ct.c_size_t), ("max_ws", ct.c_size_t),
        ("process_limit", win.DWORD), ("affinity", ct.c_size_t),
        ("priority", win.DWORD), ("scheduling", win.DWORD),
    ]


class ExtendedLimits(ct.Structure):
    _fields_ = [("basic", BasicLimits), ("io", ct.c_uint64 * 6), ("memory", ct.c_size_t * 4)]


create_job = api("CreateJobObjectW", win.HANDLE, win.LPVOID, win.LPCWSTR)
set_limits = api("SetInformationJobObject", win.BOOL, win.HANDLE, ct.c_int, win.LPVOID, win.DWORD)
assign = api("AssignProcessToJobObject", win.BOOL, win.HANDLE, win.HANDLE)
open_process = api("OpenProcess", win.HANDLE, win.DWORD, win.BOOL, win.DWORD)
image_name = api("QueryFullProcessImageNameW", win.BOOL, win.HANDLE, win.DWORD, win.LPWSTR, ct.POINTER(win.DWORD))
wait = api("WaitForSingleObject", win.DWORD, win.HANDLE, win.DWORD)
close = api("CloseHandle", win.BOOL, win.HANDLE)


def console_job(port):
    # Windows releases this non-inheritable handle even when the console is closed with X.
    job = create_job(None, fr"Local\AristaLogs-{port}")
    if not job:
        raise ct.WinError(ct.get_last_error())
    if ct.get_last_error() == 183:  # ERROR_ALREADY_EXISTS
        close(job)
        raise RuntimeError("Ya hay una consola de registros abierta para este puerto.")
    limits = ExtendedLimits()
    limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    if not set_limits(job, 9, ct.byref(limits), ct.sizeof(limits)):
        error = ct.WinError(ct.get_last_error())
        close(job)
        raise error
    return job


def bind_bot(job, pid, exe):
    # SYNCHRONIZE | QUERY_LIMITED_INFORMATION | SET_QUOTA | TERMINATE
    handle = open_process(0x101101, False, pid)
    if not handle:
        raise ct.WinError(ct.get_last_error())
    try:
        path = ct.create_unicode_buffer(32768)
        size = win.DWORD(len(path))
        if not image_name(handle, 0, path, ct.byref(size)):
            raise ct.WinError(ct.get_last_error())
        if Path(path.value).resolve() != exe.resolve():
            raise RuntimeError("Otro programa ocupa el puerto. No se ha modificado.")
        if not assign(job, handle):
            raise ct.WinError(ct.get_last_error())
        return handle
    except BaseException:
        close(handle)
        raise


def listener(port):
    rows = subprocess.check_output(["netstat.exe", "-ano", "-p", "tcp"]).splitlines()
    for row in rows:
        fields = row.split()
        if len(fields) == 5 and fields[1:3] == [f"127.0.0.1:{port}".encode(), b"0.0.0.0:0"]:
            return int(fields[-1])
    return None


def new_entries(previous, current):
    # The dashboard returns a sliding window, newest first. Preserve repeated messages.
    for overlap in range(min(len(previous), len(current)), 0, -1):
        if previous[:overlap] == current[-overlap:]:
            return reversed(current[:-overlap])
    return reversed(current)


def load_panel_token():
    path = os.getenv("ARISTA_TOKEN_FILE")
    if not path:
        base = os.getenv("LOCALAPPDATA")
        if base:
            path = str(Path(base) / "AristaBot" / "panel-token.txt")
    if not path:
        return None
    try:
        tok = Path(path).read_text(encoding="utf-8").strip()
        return tok or None
    except OSError:
        return None


def follow(handle, url):
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    previous = []
    offline = False
    while wait(handle, 0) == 258:  # WAIT_TIMEOUT: process is still running
        try:
            headers = {}
            token = load_panel_token()
            if token:
                headers["Authorization"] = f"Bearer {token}"
            req = urllib.request.Request(url + "/api/estado", headers=headers)
            with client.open(req, timeout=3) as response:
                status = json.load(response)
            current = status["registro"]
            if offline:
                print("Conectado.")
            offline = False
            for entry in new_entries(previous, current):
                nivel = entry.get("nivel") or "INFO"
                print(f"[{entry['hora']}] [{nivel}] [{entry['cuenta']}] {entry['msg']}")
            previous = current
        except (OSError, ValueError, KeyError) as error:
            if not offline:
                print(f"Esperando al panel... {error}")
            offline = True
        wait(handle, 500)


def main():
    port = int(os.getenv("ARISTA_PORT") or os.getenv("MURDERBOT_PORT") or 8800)
    url = f"http://127.0.0.1:{port}"
    exe = ROOT / "arista-bot.exe"
    if not exe.is_file():
        exe = ROOT / "rust/target/release/arista-bot.exe"
    if not exe.is_file():
        raise RuntimeError(f"No se encuentra {exe}")
    job = console_job(port)
    try:
        pid = listener(port)
        if pid is None:
            bot = subprocess.Popen([str(exe)], cwd=ROOT)
            pid = bot.pid
        handle = bind_bot(job, pid, exe)
        try:
            print(f"ARISTA BOT   |   PID {pid}   |   {url}")
            print("Registros en directo. Cierra esta ventana o pulsa Ctrl+C para apagar Arista Bot.\n")
            follow(handle, url)
        finally:
            close(handle)
    finally:
        close(job)


if __name__ == "__main__":
    sys.stdout.reconfigure(errors="replace")
    try:
        main()
    except KeyboardInterrupt:
        pass
    except (OSError, RuntimeError, ValueError) as error:
        print(f"Error: {error}")
        sys.exit(1)
