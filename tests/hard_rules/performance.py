"""Fixed reference from three 0.1.0-35 headless 1080p sessions on the development host."""
import json
import math
from pathlib import Path
import runpy
import sys

distribution = runpy.run_path(str(Path(__file__).resolve().parents[1] / "desktop_metrics.py"))["distribution"]


def failure(metric, stats, limit, critical=None):
    values = " ".join(f"{key}={stats[key]:.3f}" for key in ("mean", "median", "min", "max", "p90", "p95", "p99"))
    return f"FAIL {metric} (ms) limit={limit:.3f} {values} critical={critical or metric}"


# Do not update these from a candidate run.
IDLE_KIB = 36539
PEAK_KIB = 285008
WARM_P95_MS = 1457.4


class LatencyExceeded(ValueError):
    pass


def check(sessions):
    if len(sessions) != 5:
        raise ValueError("Need five complete desktop sessions")
    warm = []
    for session in sessions:
        expected = ["desktop", "idle", "idle_cpu"] + ["launcher", "tool_closed"] * 21 + ["closed"]
        if [r["stage"] for r in session] != expected:
            raise ValueError("Incomplete workload")
        desktop, idle, cpu, *cycles, closed = session
        if (desktop["mode"], desktop["backend"], desktop["output"], desktop["x11"]) != (
                "desktop-launcher", "headless", [1920, 1080], False):
            raise ValueError("Wrong workload")
        if desktop["renderer"] != "pixman" or desktop["wallpaper"] != "nightfall":
            raise ValueError("Changed renderer or wallpaper")
        if any(r["pss_kib"] <= 0 or r["pss_kib"] != sum(p["pss_kib"] for p in r["processes"])
               for r in [desktop, idle, *cycles, closed]):
            raise ValueError("Missing process accounting")
        if cpu["seconds"] < 3 or 100 * cpu["ticks"] / cpu["hz"] / cpu["seconds"] > 1:
            raise ValueError("Idle CPU exceeds 1% or sample too short")
        if closed["samples"] < 21 or closed["peak_pss_kib"] <= 0:
            raise ValueError("Missing peak samples")
        if max(closed["peak_pss_kib"], *(r["pss_kib"] for r in cycles)) > PEAK_KIB * 1.05:
            raise ValueError("Peak process tree PSS exceeds baseline by over 5%")
        if max(idle["pss_kib"], closed["pss_kib"]) > IDLE_KIB * 1.05:
            raise ValueError("Idle process tree PSS exceeds baseline by over 5%")
        for i, (opened, returned) in enumerate(zip(cycles[::2], cycles[1::2]), 1):
            if opened["run"] != i or returned["run"] != i or not (0 < opened["mapped_ms"] < math.inf):
                raise ValueError("Missing or repeated launch")
            if i > 1:
                warm.append(opened["mapped_ms"])
    stats = distribution(warm)
    limit = WARM_P95_MS * 1.10
    if stats["p95"] > limit:
        raise LatencyExceeded(failure("desktop.map", stats, limit))
    return stats


if __name__ == "__main__":
    check([list(map(json.loads, Path(p).read_text().splitlines())) for p in sys.argv[1:]])
