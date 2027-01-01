"""Negative controls for real timing and process accounting gates."""
import contextlib
import io
from pathlib import Path
import runpy
import unittest

ROOT = Path(__file__).parent
launcher = runpy.run_path(str(ROOT / "launcher.py"))
desktop = runpy.run_path(str(ROOT / "performance.py"))


class Budgets(unittest.TestCase):
    def test_exclude_five_warmups_and_fail_each_budget_independently(self):
        rows = [dict(non_gtk=200, paint=400, filter=25, escape=25)] * 5
        rows.extend(dict(non_gtk=50, paint=180, filter=16, escape=16) for _ in range(100))
        with contextlib.redirect_stdout(io.StringIO()):
            launcher["check"](rows)
            with self.assertRaises(ValueError):
                launcher["check"](rows[:-1])
            for key in ("non_gtk", "filter", "escape"):
                slow = dict(rows[-1], **{key: 51})
                launcher["check"](rows[:-5] + [slow] * 5)
                with self.subTest(key=key), self.assertRaises(AssertionError):
                    launcher["check"](rows[:-6] + [slow] * 6)

    def test_peak_and_idle_pss_are_independent_of_latency(self):
        def record(stage, amount=36000, **fields):
            return dict(stage=stage, pss_kib=amount, processes=[dict(pss_kib=amount)], **fields)

        rows = [record("desktop", mode="desktop-launcher", backend="headless", output=[1920, 1080],
                       renderer="pixman", wallpaper="nightfall", x11=False), record("idle"),
                dict(stage="idle_cpu", seconds=3, ticks=1, hz=100)]
        for i in range(1, 22):
            rows.extend([record("launcher", run=i, mapped_ms=1), record("tool_closed", run=i)])
        rows.append(record("closed", samples=32, peak_pss_kib=280000))
        with contextlib.redirect_stdout(io.StringIO()):
            desktop["check"]([rows] * 5)
            slow = [dict(row, mapped_ms=1700) if row["stage"] == "launcher" else row for row in rows]
            with self.assertRaises(desktop["LatencyExceeded"]):
                desktop["check"]([slow] * 5)
            for i, data in [(1, record("idle", 39000)), (-1, dict(peak_pss_kib=300000)),
                            (-1, dict(samples=0)), (2, dict(ticks=10)),
                            (5, dict(pss_kib=1))]:
                altered = rows.copy()
                altered[i] = dict(rows[i], **data)
                with self.subTest(change=data), self.assertRaises(ValueError):
                    desktop["check"]([rows, altered, rows, rows, rows])


if __name__ == "__main__":
    unittest.main()
