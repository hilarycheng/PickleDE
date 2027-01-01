"""Run with /usr/bin/python3 -B tests/test_desktop_metrics.py."""
import unittest

from desktop_metrics import CORE, distribution, settled, summarize, totals


class DesktopMetrics(unittest.TestCase):
    def setUp(self):
        self.idle = {i: dict(name=name, pss_kib=100, start_ticks=20)
                     for i, name in enumerate(sorted(CORE), 1)}
        self.idle[5] = dict(name="Xwayland", pss_kib=85, start_ticks=21)

    def test_tools_are_additional_to_the_settings_bridge(self):
        visible = {**self.idle, 6: dict(name="picklede-preferences", pss_kib=200, start_ticks=30)}
        self.assertEqual(totals(visible), dict(pss_kib=685, core_pss_kib=400, other_pss_kib=285))
        self.assertEqual(totals(self.idle)["other_pss_kib"], 85)
        self.assertFalse(settled(self.idle, visible))

    def test_residency_ignores_memory_changes_but_detects_restarts(self):
        end = {pid: dict(p, pss_kib=109) for pid, p in self.idle.items()}
        self.assertTrue(settled(self.idle, end))
        end[1]["start_ticks"] += 1
        self.assertFalse(settled(self.idle, end))
        del end[1]
        self.assertFalse(settled(self.idle, end))

    def test_median_and_nearest_rank_p95(self):
        self.assertEqual(distribution(range(20, 0, -1)), dict(samples=20, mean=10.5, median=10.5, min=1, max=20, p90=18, p95=19, p99=20))

    def test_only_matching_complete_sessions(self):
        amounts = totals(self.idle)
        desktop = dict(stage="desktop", mode="desktop", backend="headless", renderer="pixman",
                       graphics_driver=None, output=[1920, 1080], wallpaper="nightfall",
                       x11=False, socket_ms=30, visible_ms=100)
        run = [desktop, dict(stage="idle", processes=list(self.idle.values()), **amounts),
               dict(stage="idle_cpu", hz=100, ticks=2, seconds=4),
               dict(stage="settings", run=1, mapped_ms=420, pss_kib=685),
               dict(stage="tool_closed", tool="settings", run=1, pss_kib=495),
               dict(stage="settings", run=2, mapped_ms=200, pss_kib=650),
               dict(stage="tool_closed", tool="settings", run=2, pss_kib=498),
               dict(stage="closed", **amounts)]
        values = summarize([run, run])["measurements"]
        self.assertEqual(values["settings_1_closed_delta_kib"]["median"], 10)
        self.assertEqual(values["settings_2_mapped_ms"]["samples"], 2)
        self.assertEqual(values["idle_cpu_percent"]["p95"], 0.5)
        with self.assertRaises(ValueError):
            summarize([run, [dict(desktop, renderer="gles"), *run[1:]]])
        with self.assertRaises(ValueError):
            summarize([run[:4] + run[5:]])

    def test_no_x11_or_optional_helpers(self):
        del self.idle[5]
        self.assertEqual(totals(self.idle)["other_pss_kib"], 0)
        for name in ("picklede-launcher", "picklede-tools", "unrelated-worker"):
            worker = dict(name=name, pss_kib=1, start_ticks=50)
            self.assertFalse(settled(self.idle, {**self.idle, 7: worker}))


if __name__ == "__main__":
    unittest.main()
