"""Accounting for only the process tree started by the private desktop harness."""

from collections import defaultdict
import json
import math
from pathlib import Path
from statistics import mean, median
import sys


CORE = frozenset({"picklede", "picklede-panel", "picklede-notifications", "picklede-settings"})


def totals(processes):
    core = sum(p["pss_kib"] for p in processes.values() if p["name"] in CORE)
    total = sum(p["pss_kib"] for p in processes.values())
    return dict(pss_kib=total, core_pss_kib=core, other_pss_kib=total - core)


def settled(idle, current):
    """Require the original residents, including an optional private XWayland."""
    return (idle.keys() == current.keys()
            and all((p["name"], p["start_ticks"]) == (current[pid]["name"], current[pid]["start_ticks"])
                    for pid, p in idle.items()))


def distribution(values):
    ordered = sorted(values)
    if not ordered or not all(math.isfinite(value) for value in ordered):
        raise ValueError("Missing or non-finite samples")
    result = dict(samples=len(ordered), mean=mean(ordered), median=median(ordered),
                  min=ordered[0], max=ordered[-1])
    for rank in (90, 95, 99):
        result[f"p{rank}"] = ordered[math.ceil(len(ordered) * rank / 100) - 1]
    return result


def summarize(sessions):
    """Keep startup and each relaunch distinct. Reject incomplete or mixed runs."""
    profile = None
    samples = defaultdict(list)
    for records in sessions:
        stages = defaultdict(list)
        for record in records:
            stages[record["stage"]].append(record)
        desktop, = stages["desktop"]
        idle, = stages["idle"]
        cpu, = stages["idle_cpu"]
        final, = stages["closed"]
        current = {k: desktop[k] for k in ("mode", "backend", "renderer", "graphics_driver",
                                           "output", "wallpaper", "x11")}
        if profile is not None and current != profile:
            raise ValueError("Use matching desktop profiles")
        profile = current
        tool, count = ("launcher", 6) if profile["mode"] == "desktop-launcher" else ("settings", 2)
        expected = list(range(1, count + 1))
        if ([r["run"] for r in stages[tool]] != expected
                or [(r["tool"], r["run"]) for r in stages["tool_closed"]] != [(tool, n) for n in expected]):
            raise ValueError(f"Missing or duplicated {tool} cycle")
        for key in ("socket_ms", "visible_ms"):
            samples[key].append(desktop[key])
        samples["idle_cpu_percent"].append(round(100 * cpu["ticks"] / cpu["hz"] / cpu["seconds"], 3))
        for proc in idle["processes"]:
            samples[proc["name"] + "_idle_kib"].append(proc["pss_kib"])
        for key in ("pss_kib", "core_pss_kib", "other_pss_kib"):
            samples["idle_" + key].append(idle[key])
            samples["closed_" + key].append(final[key])
        for opened, closed in zip(stages[tool], stages["tool_closed"], strict=True):
            prefix = f"{tool}_{opened['run']}_"
            samples[prefix + "mapped_ms"].append(opened["mapped_ms"])
            samples[prefix + "open_kib"].append(opened["pss_kib"])
            samples[prefix + "closed_delta_kib"].append(closed["pss_kib"] - idle["pss_kib"])
    if profile is None:
        raise ValueError("Supply at least one completed session")
    return dict(profile=profile, measurements={k: distribution(v) for k, v in samples.items()})


if __name__ == "__main__":
    runs = ([json.loads(line) for line in Path(path).read_text().splitlines()] for path in sys.argv[1:])
    print(json.dumps(summarize(runs), indent=2))
