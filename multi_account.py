"""multi_account — Multi-instance Evony farm/main coordinator (Pandora/Panda Games parity).

Manages 1 to N BlueStacks instances concurrently or in staggered round-robin loops:
  - Auto-discovers accounts from BlueStacks `bluestacks.conf`
  - Assigns per-account roles (`main`, `farm`, `alt`), presets, stamina reserves, and tasks
  - Isolates failures/disconnects per account so a disconnect on 1 account never halts the rest
  - Supports dry-run / pure-logic scheduling with injectable workers (zero live taps in tests).
"""

from __future__ import annotations

import json
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Callable, Optional

import adb_client
import config


@dataclass
class AccountProfile:
    instance_id: str
    name: str
    device: str
    role: str = "farm"                 # "main" | "farm" | "alt"
    evony_pkg: str = config.EVONY_PKG
    lang: str = "es"                   # "es" | "en" | "auto"
    width: int = 540
    height: int = 960
    enabled: bool = True
    preset_slot: int = 1               # 1-based march preset (e.g. 1 T1 Cav + general)
    max_marches: int = 5
    min_stamina_reserve: int = 200
    tasks: list[str] = field(default_factory=lambda: ["fast_rally", "stamina"])
    cooldown_s: float = 15.0

    @property
    def frame_wh(self) -> tuple[int, int]:
        return (self.width, self.height)


@dataclass
class AccountStatus:
    name: str
    device: str
    role: str
    state: str = "idle"                # idle | running | disconnected | error | paused
    rallies_joined: int = 0
    bosses_hunted: int = 0
    last_tick: float = 0.0
    last_error: str = ""


class MultiAccountConfig:
    """Load, save, or bootstrap multi-account profiles from BlueStacks."""

    def __init__(self, accounts: Optional[list[AccountProfile]] = None):
        self.accounts: list[AccountProfile] = list(accounts or [])

    @classmethod
    def from_bluestacks_conf(cls, conf_path: Optional[str] = None,
                             main_names: tuple[str, ...] = (),
                             only_online: bool = False) -> "MultiAccountConfig":
        instances = adb_client.discover_bluestacks(conf_path=conf_path, check_online=only_online)
        main_set = {n.strip().lower() for n in main_names}
        profiles: list[AccountProfile] = []
        for idx, inst in enumerate(instances):
            if only_online and not inst.online:
                continue
            is_main = (inst.display_name.strip().lower() in main_set) or (not main_set and idx == 0)
            role = "main" if is_main else "farm"
            tasks = (["fast_rally", "boss_hunter", "stamina", "auto_shield"]
                     if is_main else ["fast_rally", "stamina", "auto_shield"])
            profiles.append(AccountProfile(
                instance_id=inst.instance_id,
                name=inst.display_name,
                device=inst.device,
                role=role,
                width=inst.width,
                height=inst.height,
                enabled=True,
                preset_slot=1,
                max_marches=6 if is_main else 5,
                tasks=tasks,
            ))
        return cls(profiles)

    def enabled_accounts(self) -> list[AccountProfile]:
        return [a for a in self.accounts if a.enabled]

    def save(self, path: str | Path) -> None:
        p = Path(path)
        p.write_text(json.dumps([asdict(a) for a in self.accounts], indent=2), encoding="utf-8")

    @classmethod
    def load(cls, path: str | Path) -> "MultiAccountConfig":
        data = json.loads(Path(path).read_text(encoding="utf-8"))
        return cls([AccountProfile(**item) for item in data])


class MultiAccountCoordinator:
    """Runs one tick across all enabled accounts with per-account fault isolation."""

    def __init__(self, accounts: list[AccountProfile],
                 worker_fn: Callable[[AccountProfile], dict],
                 max_workers: int = 4,
                 clock: Callable[[], float] = time.time):
        self.accounts = [a for a in accounts if a.enabled]
        self.worker_fn = worker_fn
        self.max_workers = max(1, min(max_workers, len(self.accounts) or 1))
        self.clock = clock
        self.statuses: dict[str, AccountStatus] = {
            a.device: AccountStatus(name=a.name, device=a.device, role=a.role)
            for a in self.accounts
        }

    def _run_one(self, acc: AccountProfile) -> AccountStatus:
        st = self.statuses[acc.device]
        if st.state == "disconnected":
            return st  # never auto-tap a disconnected account without consent
        st.state = "running"
        try:
            res = self.worker_fn(acc) or {}
            if res.get("disconnected"):
                st.state = "disconnected"
                st.last_error = "disconnect detected (paused for safety)"
            else:
                st.state = "idle"
                st.rallies_joined += int(res.get("rallies_joined", 0))
                st.bosses_hunted += int(res.get("bosses_hunted", 0))
                st.last_error = ""
        except Exception as exc:
            st.state = "error"
            st.last_error = str(exc)
        st.last_tick = self.clock()
        return st

    def tick_all(self, parallel: bool = True) -> dict[str, AccountStatus]:
        """Run one cycle across all enabled non-disconnected accounts."""
        due = [
            a for a in self.accounts
            if self.statuses[a.device].state != "disconnected"
        ]
        if not parallel or len(due) <= 1 or self.max_workers == 1:
            for acc in due:
                self._run_one(acc)
            return dict(self.statuses)

        with ThreadPoolExecutor(max_workers=self.max_workers) as pool:
            futs = [pool.submit(self._run_one, acc) for acc in due]
            for f in as_completed(futs):
                f.result()
        return dict(self.statuses)

    def summary(self) -> list[dict]:
        return [asdict(self.statuses[a.device]) for a in self.accounts]


def _selftest() -> bool:
    ok = True

    accs = [
        AccountProfile("Pie64", "TOMAS R3", "127.0.0.1:5555", role="main"),
        AccountProfile("Pie64_1", "TOM FARM 1", "127.0.0.1:5565", role="farm"),
        AccountProfile("Pie64_2", "TOM FARM 2", "127.0.0.1:5575", role="farm"),
        AccountProfile("Pie64_3", "DISABLED", "127.0.0.1:5585", role="farm", enabled=False),
    ]

    calls = []

    def fake_worker(acc: AccountProfile):
        calls.append(acc.name)
        if acc.name == "TOM FARM 1":
            return {"disconnected": True}
        if acc.name == "TOM FARM 2":
            raise RuntimeError("transient adb timeout")
        return {"rallies_joined": 2, "bosses_hunted": 1}

    coord = MultiAccountCoordinator(accs, worker_fn=fake_worker, max_workers=3, clock=lambda: 100.0)
    st1 = coord.tick_all(parallel=True)

    # Disabled account skipped; main succeeded; farm1 disconnected; farm2 error isolated
    if len(st1) != 3:
        print(f"FAIL active account count: {len(st1)}")
        ok = False
    if st1["127.0.0.1:5555"].rallies_joined != 2 or st1["127.0.0.1:5555"].bosses_hunted != 1:
        print(f"FAIL main stats: {st1['127.0.0.1:5555']}")
        ok = False
    if st1["127.0.0.1:5565"].state != "disconnected":
        print(f"FAIL farm1 disconnect isolation: {st1['127.0.0.1:5565']}")
        ok = False
    if st1["127.0.0.1:5575"].state != "error":
        print(f"FAIL farm2 error isolation: {st1['127.0.0.1:5575']}")
        ok = False

    # Second tick must NOT re-call the disconnected account
    calls.clear()
    coord.tick_all(parallel=False)
    if "TOM FARM 1" in calls or "TOMAS R3" not in calls:
        print(f"FAIL disconnect pause on tick 2: calls={calls}")
        ok = False

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
