"""Fixed reference from three 0.1.0-35 headless 1080p sessions on the development host."""
import json
import math
from pathlib import Path
import sys

# Do not update these from a candidate run.
IDLE_KIB = 36539
PEAK_KIB = 285008
WARM_P95_MS = 1457.4


class LatencyExceeded(ValueError):
    pass


def check(sessions, *, resources_only=False):
    if len(sessions) != 3:
        raise ValueError("Need three complete desktop sessions")
    warm = []
    for session in sessions:
        expected = ["desktop", "idle", "idle_cpu"] + ["launcher", "tool_closed"] * 6 + ["closed"]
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
        if closed["samples"] < 6 or closed["peak_pss_kib"] <= 0:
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
    p95 = sorted(warm)[math.ceil(len(warm) * .95) - 1]
    print(f'Warm map p95 {p95} ms, peak {max(s[-1]["peak_pss_kib"] for s in sessions)} KiB')
    if not resources_only and p95 > WARM_P95_MS * 1.10:
        raise LatencyExceeded("Warm map p95 exceeds baseline by over 10%")


if __name__ == "__main__":
    check([list(map(json.loads, Path(p).read_text().splitlines())) for p in sys.argv[1:]])
