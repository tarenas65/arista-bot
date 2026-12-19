#!/usr/bin/env python3
"""run_multi.py — Multi-account BlueStacks launcher for murder-bot (Windows + 540x960 + ES/EN).

Modes:
  python run_multi.py --check                   # Read-only live check of all BlueStacks instances (0 taps)
  python run_multi.py --check --instance "TOM FARM"
  python run_multi.py --live --instance "TOM FARM" --cycles 1   # Run live fast_rally on 1 instance
  python run_multi.py --live --cycles 0         # Continuous 24/7 multi-account loop (Ctrl+C to stop)
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

import adb_client
import boss_hunter
import config
import fast_rally
import i18n_ocr
import multi_account
import nav
import ocr_read
import scale_ui
import screen_fsm


def check_instance(acc: multi_account.AccountProfile) -> dict:
    """Read-only live diagnostic on one BlueStacks instance (ZERO taps)."""
    cli = adb_client.AdbClient(acc.device)
    info = {
        "name": acc.name,
        "device": acc.device,
        "role": acc.role,
        "online": adb_client.is_port_open(int(acc.device.split(":")[1])),
        "evony_running": False,
        "resolution": None,
        "screen": "offline",
        "rallies_visible": 0,
        "bosses_visible": 0,
        "ocr_sample": [],
        "error": "",
    }
    if not info["online"]:
        return info
    try:
        # Ensure ADB daemon is connected to the TCP port
        cli.connect(timeout=12.0)
        info["resolution"] = cli.screen_size()
        info["evony_running"] = cli.pidof(acc.evony_pkg)
        img = cli.screencap()
        if img is None:
            info["screen"] = "no_frame"
            return info
        wh = scale_ui.frame_size(img)
        if screen_fsm.is_disconnect(img):
            info["screen"] = "disconnect"
            return info
        fsm_state = screen_fsm.identify(img)
        toks = ocr_read.read_all(img)
        hint = ocr_read.screen_hint(img)
        if hint:
            info["screen"] = hint
        elif fsm_state != "unknown":
            info["screen"] = fsm_state
        elif nav.is_city(toks):
            info["screen"] = "city"
        elif nav.is_worldmap(toks):
            info["screen"] = "world_map"
        elif i18n_ocr.has_any(i18n_ocr.join_tokens(toks), "alliance_war"):
            info["screen"] = "alliance_war"
        else:
            info["screen"] = "other"

        rallies = fast_rally.parse_war_buttons(toks, wh)
        info["rallies_visible"] = sum(1 for r in rallies if r["status"] == "joinable")
        info["bosses_visible"] = len(boss_hunter.parse_map_bosses(toks))
        info["ocr_sample"] = [str(t) for t, _, cf in toks if cf >= 0.65][:8]
    except Exception as exc:
        info["error"] = str(exc)
    return info


def run_live_worker(acc: multi_account.AccountProfile) -> dict:
    """Execute one live cycle on an account (gem-safe + disconnect-safe)."""
    cli = adb_client.AdbClient(acc.device)
    cli.connect(timeout=12.0)
    if not cli.pidof(acc.evony_pkg):
        return {"rallies_joined": 0, "bosses_hunted": 0, "disconnected": False}

    img = cli.screencap()
    if img is None:
        return {"rallies_joined": 0, "bosses_hunted": 0, "disconnected": False}
    if screen_fsm.is_disconnect(img) or ocr_read.screen_hint(img) == "disconnect":
        return {"rallies_joined": 0, "bosses_hunted": 0, "disconnected": True}

    result = {"rallies_joined": 0, "bosses_hunted": 0, "disconnected": False}

    if "fast_rally" in acc.tasks:
        fr = fast_rally.FastRallyRunner(
            cfg=fast_rally.FastRallyConfig(
                device=acc.device,
                max_marches=acc.max_marches,
                preset_slot=acc.preset_slot,
            ),
            adb=cli,
        )
        if fr.on_war_screen(img):
            r = fr.join_cycle()
            result["rallies_joined"] += r.get("rallies_joined", 0)
            if r.get("disconnected"):
                result["disconnected"] = True
                return result

    if "boss_hunter" in acc.tasks and acc.role == "main":
        if nav.is_worldmap(ocr_read.read_all(img)):
            bh = boss_hunter.BossHunter(
                cfg=boss_hunter.BossHuntConfig(
                    device=acc.device,
                    min_stamina_reserve=acc.min_stamina_reserve,
                    max_swipes=2,
                ),
                adb=cli,
            )
            r = bh.hunt_once(current_stamina=500, idle_marches=1)
            result["bosses_hunted"] += r.get("bosses_hunted", 0)
            if r.get("disconnected"):
                result["disconnected"] = True

    return result


def load_accounts(args) -> list[multi_account.AccountProfile]:
    cfg_path = Path(args.config) if args.config else None
    if cfg_path and cfg_path.is_file():
        mac = multi_account.MultiAccountConfig.load(cfg_path)
    else:
        mac = multi_account.MultiAccountConfig.from_bluestacks_conf(only_online=not args.all)
    accs = mac.enabled_accounts()
    if args.instance:
        needle = args.instance.strip().lower()
        accs = [a for a in accs if needle in a.name.lower() or needle in a.device.lower()]
    return accs


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="Multi-account BlueStacks runner for murder-bot")
    ap.add_argument("--check", action="store_true", help="Read-only live check (0 taps)")
    ap.add_argument("--live", action="store_true", help="Run live gem-safe actions on instances")
    ap.add_argument("--all", action="store_true", help="Include offline BlueStacks instances")
    ap.add_argument("--instance", default="", help="Filter by instance name or port (e.g. 'TOM FARM' or '5555')")
    ap.add_argument("--config", default="", help="Path to accounts.json (optional; defaults to bluestacks.conf)")
    ap.add_argument("--save-config", default="", help="Save discovered accounts to JSON file")
    ap.add_argument("--cycles", type=int, default=1, help="Number of cycles in --live mode (0 = infinite)")
    ap.add_argument("--interval", type=float, default=12.0, help="Seconds between cycles in --live mode")
    ap.add_argument("--workers", type=int, default=3, help="Max parallel account workers")
    args = ap.parse_args(argv)

    print(f"ADB binary: {adb_client.find_adb()}")
    accs = load_accounts(args)
    if not accs:
        print("No matching BlueStacks instances found.")
        return 1

    if args.save_config:
        multi_account.MultiAccountConfig(accs).save(args.save_config)
        print(f"Saved {len(accs)} account profile(s) to {args.save_config}")

    if args.check or not args.live:
        print(f"\nChecking {len(accs)} instance(s) [READ-ONLY, 0 taps]:\n")
        for acc in accs:
            info = check_instance(acc)
            res = f"{info['resolution'][0]}x{info['resolution'][1]}" if info["resolution"] else "-"
            status = "ONLINE" if info["online"] else "OFFLINE"
            evony = "Evony=UP" if info["evony_running"] else "Evony=DOWN"
            extra = f"rallies={info['rallies_visible']} bosses={info['bosses_visible']}"
            if info["error"]:
                extra += f" err={info['error']}"
            print(f"  [{status:7s}] {info['name']:14s} ({info['device']}) role={info['role']:4s} "
                  f"res={res:8s} {evony:10s} screen={info['screen']:13s} {extra}")
            if info["ocr_sample"]:
                print(f"             OCR: {', '.join(info['ocr_sample'][:6])}")
        return 0

    # Live mode
    coord = multi_account.MultiAccountCoordinator(accs, worker_fn=run_live_worker, max_workers=args.workers)
    cycle = 0
    try:
        while args.cycles == 0 or cycle < args.cycles:
            cycle += 1
            statuses = coord.tick_all(parallel=args.workers > 1)
            print(f"\n=== Cycle {cycle} ===")
            for st in statuses.values():
                print(f"  {st.name:14s} ({st.device}) state={st.state:12s} "
                      f"rallies={st.rallies_joined} bosses={st.bosses_hunted} {st.last_error}")
            if args.cycles == 0 or cycle < args.cycles:
                time.sleep(args.interval)
    except KeyboardInterrupt:
        print("\nStopped by user.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
