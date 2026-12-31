"""Check the inherited logical CPU and Linux PSI before launching the workload."""
import os
from pathlib import Path
import time

# SL01–SL04. Values are percentages of each one-second interval.
LIMITS = {"cpu_busy": 20, "cpu": 10, "io": 5, "memory": 1}
QUIET_SECONDS = 15  # SL05
WAIT_SECONDS = 60  # SL06


def sample(cpu, proc=Path("/proc")):
    if os.sched_getaffinity(0) != {cpu}:
        raise ValueError("SP12: CPU affinity changed")
    row, = [line for line in (proc / "stat").read_text().splitlines()
            if line.split()[:1] == [f"cpu{cpu}"]]
    ticks = tuple(map(int, row.split()[1:9]))
    if len(ticks) != 8 or min(ticks) < 0:
        raise ValueError("Invalid CPU counters")
    pressure = {}
    for resource in ("cpu", "io", "memory"):
        lines = (proc / "pressure" / resource).read_text().splitlines()
        some, = [line for line in lines if line.startswith("some ")]
        total, = [int(s[6:]) for s in some.split() if s.startswith("total=")]
        if total < 0:
            raise ValueError("Invalid PSI total")
        pressure[resource] = total
    return time.monotonic_ns(), ticks, pressure


def usage(previous, current):
    before, ticks, psi = previous
    now, next_ticks, next_psi = current
    elapsed = now - before
    delta = [b - a for a, b in zip(ticks, next_ticks, strict=True)]
    total = sum(delta)
    if elapsed <= 0 or total <= 0 or min(delta) < 0:
        raise ValueError("Missing or decreasing CPU counters")
    # Do not count iowait as CPU execution. Guest ticks are already included.
    result = {"cpu_busy": 100 * (total - delta[3] - delta[4]) / total}
    for resource in ("cpu", "io", "memory"):
        stalled = next_psi[resource] - psi[resource]
        if stalled < 0:
            raise ValueError("Decreasing PSI counters")
        result[resource] = 100_000 * stalled / elapsed  # microseconds / nanoseconds
    return result


def preflight():
    cpu, = os.sched_getaffinity(0)
    previous = sample(cpu)
    start = previous[0]
    second = 1_000_000_000
    deadline = start + WAIT_SECONDS * second
    quiet = 0
    samples = []
    while previous[0] < deadline:
        remaining = deadline - time.monotonic_ns()
        if remaining <= 0:
            break
        time.sleep(min(second, remaining) / second)
        current = sample(cpu)
        interval = current[0] - previous[0]
        if interval < second and current[0] >= deadline:
            break
        values = usage(previous, current)
        busy = [key for key, limit in LIMITS.items() if values[key] > limit]
        if not second <= interval <= second * 1.5:
            busy.append("sampling_gap")
        samples.append(dict(elapsed_ns=current[0] - start, over=busy, **values))
        quiet = 0 if busy else quiet + min(interval, deadline - previous[0])
        previous = current
        if quiet >= QUIET_SECONDS * second:
            return dict(ready=True, cpu=cpu, samples=samples)
    if not samples:
        raise ValueError("No system load samples")
    return dict(ready=False, cpu=cpu, samples=samples)
