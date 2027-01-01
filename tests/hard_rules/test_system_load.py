"""Deterministic SL01–SL06 and release checks. No desktop or acceptance workload."""
import contextlib
import io
import json
from pathlib import Path
import runpy
import shutil
import subprocess as sp
import tempfile
import unittest
from unittest.mock import patch

RULES = Path(__file__).resolve().parent
ROOT = RULES.parents[1]
load = runpy.run_path(str(RULES / "system_load.py"))
runner = runpy.run_path(str(ROOT / "scripts/verify-rules"))
guard = runpy.run_path(str(ROOT / "scripts/rule-guard"))
BOUNDARY = dict(cpu_busy=20, cpu=10, io=5, memory=1)


class Load(unittest.TestCase):
    def simulate(self, pattern):
        now = 0
        ticks = [0] * 8
        totals = dict(cpu=0, io=0, memory=0)
        intervals = iter(pattern)

        def advance(seconds):
            nonlocal now
            self.assertGreater(seconds, 0)
            self.assertLessEqual(seconds, 1)
            now += round(seconds * 1e9)
            values = dict(BOUNDARY, **next(intervals))
            ticks[0] += values["cpu_busy"]
            ticks[3] += 100 - values["cpu_busy"]
            for name in totals:
                totals[name] += values[name] * 10_000

        def read(cpu):
            self.assertEqual(cpu, 3)
            return now, tuple(ticks), totals.copy()

        preflight = load["preflight"]
        with patch.dict(preflight.__globals__, sample=read), patch("os.sched_getaffinity", return_value={3}), \
                patch("time.monotonic_ns", side_effect=lambda: now), patch("time.sleep", side_effect=advance):
            decision = preflight()
        return now / 1e9, decision

    def test_sl01_sl02_sl03_sl04_each_limit_is_inclusive_and_independent(self):
        self.assertEqual(load["LIMITS"], BOUNDARY)
        elapsed, result = self.simulate([{}] * 15)
        self.assertTrue(result["ready"])
        self.assertEqual(elapsed, 15)
        for key, limit in BOUNDARY.items():
            with self.subTest(key=key):
                elapsed, result = self.simulate([{key: limit + 1}] * 60)
                self.assertFalse(result["ready"])
                self.assertEqual(elapsed, 60)
                self.assertEqual([r["over"] for r in result["samples"]], [[key]] * 60)

    def test_sl05_one_spike_invalidates_the_entire_streak(self):
        elapsed, result = self.simulate([{}] * 14 + [dict(io=6)] + [{}] * 15)
        self.assertTrue(result["ready"])
        self.assertEqual(elapsed, 30)

    def test_sl06_deadline_includes_the_last_quiet_interval(self):
        for busy, ready in [(45, True), (46, False)]:
            with self.subTest(busy=busy):
                elapsed, result = self.simulate([dict(memory=2)] * busy + [{}] * (60 - busy))
                self.assertEqual(elapsed, 60)
                self.assertIs(result["ready"], ready)

    def test_per_cpu_counters_and_psi_deltas_ignore_host_average_and_guest(self):
        with tempfile.TemporaryDirectory() as tmp, patch("os.sched_getaffinity", return_value={3}):
            proc = Path(tmp)
            (proc / "pressure").mkdir()
            def write(delta):
                (proc / "stat").write_text("cpu 100 0 0 0 0 0 0 0\ncpu30 99 0 0 1 0 0 0 0\n"
                                            f"cpu3 {20*delta} 0 0 {50*delta} {30*delta} 0 0 0 10 5\n")
                for name in ("cpu", "io", "memory"):
                    (proc / "pressure" / name).write_text(
                        f"some avg10=99 total={100 + BOUNDARY[name]*delta*10000}\nfull avg10=0 total=0\n")
            with patch("time.monotonic_ns", side_effect=[0, 10**9]):
                write(0)
                a = load["sample"](3, proc)
                write(1)
                b = load["sample"](3, proc)
            self.assertEqual(load["usage"](a, b), BOUNDARY)
            with self.assertRaises(ValueError):
                load["usage"](a, a)
            with self.assertRaises(ValueError):
                load["usage"](a, (b[0], b[1], dict(b[2], memory=0)))
            (proc / "pressure/io").write_text("full avg10=0 total=0\n")
            with self.assertRaises(ValueError):
                load["sample"](3, proc)
            (proc / "pressure/io").unlink()
            with self.assertRaises(FileNotFoundError):
                load["sample"](3, proc)
            with self.assertRaises(ValueError):
                load["sample"](0, proc)
        with patch("os.sched_getaffinity", return_value={0, 1}), self.assertRaises(ValueError):
            load["preflight"]()


class Verdict(unittest.TestCase):
    def run_fixture(self, ready, *, latency=1, peak=280000, ticks=0, broken=False, preview_mode=False, slow_launcher=False):
        def entry(stage, **fields):
            return dict(stage=stage, pss_kib=36000, processes=[dict(pss_kib=36000)], **fields)
        rows = [entry("desktop", mode="desktop-launcher", backend="headless", output=[1920,1080],
                      renderer="pixman", wallpaper="nightfall", x11=False), entry("idle"),
                dict(stage="idle_cpu", seconds=3, ticks=ticks, hz=100)]
        functional = preview_mode or not ready
        if functional:
            rows.pop()
        for i in range(1, 7 if functional else 22):
            rows.extend([entry("launcher", run=i, mapped_ms=latency), entry("tool_closed", run=i)])
        if not functional:
            rows.append(entry("closed", samples=32, peak_pss_kib=peak))
        events = []

        def run(cmd, **kw):
            self.assertTrue(kw["check"])
            if cmd[1] == "scripts/measure-launcher":
                events.append("launcher")
                self.assertEqual("--functional" in cmd, preview_mode or not ready)
                if slow_launcher:
                    raise sp.CalledProcessError(76, cmd)
                if broken:
                    raise sp.CalledProcessError(1, cmd)
            elif cmd[1] == "scripts/headless":
                self.assertEqual(cmd[2], "desktop-launcher-functional" if functional else "desktop-launcher-final")
                events.append("desktop")
                for row in rows:
                    print(json.dumps(row), file=kw["stdout"])

        def output(cmd, **kw):
            # Isolate the workload fixture from the GTK and private-seat executables.
            if cmd[1] == "scripts/measure-launcher":
                run(cmd, check=True)
                if functional:
                    return "Functional checks only. No launcher timing verdict.\n" * 4
                return "\n".join(json.dumps(dict(apps=n)) for n in (100, 180, 500, 1000))
            if cmd[2] == "rust/preferences/tests/headless.py":
                self.assertIn(cmd[-1], ("aw01", "aw02", "aw03", "aw04", "aw18", "ux01", "ux02", "gr06"))
                return f"test headless::app_workspaces::{cmd[-1]}_fixture ... ok"
            self.assertEqual(cmd[2], "tests/hard_rules/workspace_launcher.py")
            return "AW05 Super+P PASS"

        def probe():
            events.append("load")
            return dict(ready=ready, cpu=3, samples=[{"io": 2 if ready else 6}])

        real = runpy.run_path
        def module(path):
            return {"preflight": probe} if path.endswith("system_load.py") else real(path)

        with tempfile.TemporaryDirectory() as tmp, patch("runpy.run_path", side_effect=module), \
                patch("subprocess.run", side_effect=run), patch("subprocess.check_output", side_effect=output), contextlib.redirect_stdout(io.StringIO()), \
                patch.dict(runner["verify"].__globals__, verify_pin=lambda *_: None,
                           run_suite=lambda *_: events.append("unit") or Path(tmp)):
            log = Path(tmp) / "report.jsonl"
            with contextlib.redirect_stderr(io.StringIO()):
                rc = runner["recorded_run"](Path(tmp), "test", log, **({"preview": True} if preview_mode else {}))
            result = json.loads(log.read_text())
            expected = ["unit"] + ([] if preview_mode else ["load"]) + ["launcher"]
            if not broken:
                expected.extend(["desktop"] * (1 if functional else 5))
            self.assertEqual(events, expected)
            if not preview_mode:
                self.assertIs(result["load"]["ready"], ready)
            else:
                self.assertNotIn("load", result)
                self.assertEqual(result["performance"], "NOT RUN")
                self.assertEqual(result["mode"], "preview")
            return rc, result["status"]

    def test_preview_skips_performance_but_requires_functionality(self):
        for ready in (False, True):
            self.assertEqual(self.run_fixture(ready, preview_mode=True, latency=2000), (0, "PREVIEW_PASS"))
            for change in (dict(peak=300000), dict(ticks=5), dict(latency=0)):
                self.assertEqual(self.run_fixture(ready, preview_mode=True, **change), (0, "PREVIEW_PASS"))
            self.assertEqual(self.run_fixture(ready, preview_mode=True, broken=True), (1, "FAIL"))

    def test_launcher_latency_miss_blocks_release(self):
        self.assertEqual(self.run_fixture(True, slow_launcher=True), (1, "FAIL"))

    def test_sl06_deferred_is_recorded_and_cannot_turn_into_pass(self):
        self.assertEqual(self.run_fixture(False, latency=2000), (75, "DEFERRED"))
        self.assertEqual(self.run_fixture(False), (75, "DEFERRED"))
        self.assertEqual(self.run_fixture(True), (0, "PASS"))

    def test_sl06_no_recheck_after_a_failed_timing_or_functional_test(self):
        self.assertEqual(self.run_fixture(True, latency=2000), (1, "FAIL"))
        for ready in (True, False):
            for args in [dict(peak=300000), dict(ticks=5), dict(broken=True), dict(latency=0)]:
                with self.subTest(ready=ready, args=args):
                    self.assertEqual(self.run_fixture(ready, **args),
                                     (1, "FAIL") if ready or args.get("broken") else (75, "DEFERRED"))


class Release(unittest.TestCase):
    def test_dist_packaging_never_launches_acceptance_or_builds_without_a_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "scripts").mkdir()
            package = shutil.copy2(ROOT / "scripts/package-session", root / "scripts")
            (root / "Cargo.toml").write_text('[package]\nversion="0.1.0"\n')
            guard_path = root / ".local/share/picklede/rules/rule-guard"
            guard_path.parent.mkdir(parents=True)
            guard_path.write_text('#!/bin/sh\necho "$@" >> calls\nexit 1\n')
            guard_path.chmod(0o700)
            for args in [["--release"], [root / "dist/custom.deb"]]:
                result = sp.run([package, *args], cwd=root, capture_output=True, text=True,
                                env=dict(HOME=tmp, PATH="/usr/bin:/bin"))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Release blocked", result.stderr)
            self.assertEqual((root / "calls").read_text().splitlines(), ["--check-release"] * 2)
            self.assertFalse((root / "dist").exists())
            for args in [["--preview"], [root / "target/local.deb"], [root / "other.deb"]]:
                result = sp.run([package, *args], cwd=root, capture_output=True, text=True,
                                env=dict(HOME=tmp, PATH="/usr/bin:/bin", PICKLEDE_RELEASE_DIR=tmp))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Preview blocked", result.stderr)
            self.assertEqual((root / "calls").read_text().splitlines()[2:], ["--check-preview"] * 3)
            self.assertFalse(list(root.rglob("*.deb")))


    def test_release_requires_external_pass_for_same_commit_pin_and_payload(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            stage = home / "stage"
            stage.mkdir()
            app = stage / "picklede"
            app.write_bytes(b"tested")
            receipt = home / "acceptance.json"
            expected = dict(status="PASS", commit="a", fingerprint="p", payload=guard["payload_digest"](stage),
                            mode="release", functional="PASS", performance="PASS",
                            load=dict(ready=True, cpu=3, samples=[{"io": 0}]))
            check = guard["require_pass"]
            with patch.dict(check.__globals__, HERE=home):
                with self.assertRaises(ValueError):
                    check("a", "p", stage)
                for change in [dict(status="DEFERRED"), dict(status="FAIL"), dict(commit="b"),
                               dict(fingerprint="q"), dict(payload="")]:
                    receipt.write_text(json.dumps(dict(expected, **change)))
                    with self.subTest(change=change), self.assertRaises(ValueError):
                        check("a", "p", stage)
                receipt.write_text(json.dumps(expected))
                check("a", "p", stage)
                preview = home / "preview.json"
                preview_mode = dict(expected, mode="preview", status="PREVIEW_PASS", performance="NOT RUN")
                for change in (dict(performance="PASS"), dict(functional="FAIL"), dict(mode="release"),
                               dict(performance="DEFERRED"), dict(commit="b"), dict(fingerprint="old")):
                    preview.write_text(json.dumps(dict(preview_mode, **change)))
                    with self.assertRaises(ValueError):
                        check("a", "p", stage, preview=True)
                preview.write_text(json.dumps(preview_mode))
                check("a", "p", stage, preview=True)
                for bad in (preview_mode, dict(expected, load=dict(ready=False, samples=[{}])),
                            dict(expected, performance="DEFERRED"), dict(expected, functional="FAIL")):
                    receipt.write_text(json.dumps(bad))
                    with self.assertRaises(ValueError):
                        check("a", "p", stage)
                receipt.write_text(json.dumps(expected))
                app.write_bytes(b"modified")
                with self.assertRaises(ValueError):
                    check("a", "p", stage, preview=True)
                with self.assertRaises(ValueError):
                    check("a", "p", stage)

    def test_preview_then_release_preserves_only_a_matching_preview_pass(self):
        accept = guard["accept"]
        for outcome in ("busy", "slow", "functional", "no-report", "different", "pass"):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as tmp:
                home = Path(tmp)
                preview = home / "preview.json"
                official = home / "acceptance.json"
                payload = b"one"

                def simulate(cmd, **kwargs):
                    if "scripts/install-session" in cmd:
                        (Path(kwargs["env"]["DESTDIR"]) / "picklede").write_bytes(payload)
                    if "--expect" not in cmd:
                        return sp.CompletedProcess(cmd, 0)
                    preview_mode = "--preview" in cmd
                    mode = "preview" if preview_mode else "release"
                    status, perf, rc = ("PREVIEW_PASS", "NOT RUN", 0) if preview_mode else ("PASS", "PASS", 0)
                    functional = "PASS"
                    if not preview_mode:
                        if outcome == "no-report":
                            return sp.CompletedProcess(cmd, 0)
                        if outcome == "busy":
                            status, perf, rc = "DEFERRED", "DEFERRED", 75
                        if outcome in ("slow", "different"):
                            status, perf, rc = "FAIL", "FAIL", 1
                        if outcome == "functional":
                            status, perf, rc, functional = "FAIL", "NOT RUN", 1, "INCOMPLETE"
                    report = dict(mode=mode, status=status, performance=perf, functional=functional,
                                  fingerprint="pin", load=dict(ready=outcome != "busy", cpu=3, samples=[{"io": 1}]))
                    Path(cmd[cmd.index("--evidence") + 1]).write_text(json.dumps(report))
                    return sp.CompletedProcess(cmd, rc)

                with patch.dict(accept.__globals__, HERE=home, candidate=lambda *_: "commit"), \
                        patch("subprocess.run", side_effect=simulate), contextlib.redirect_stdout(io.StringIO()):
                    accept(home, None, "pin", preview=True)
                    self.assertFalse(official.exists())
                    prior = json.loads(preview.read_text())
                    self.assertEqual(prior["performance"], "NOT RUN")
                    if outcome == "different":
                        payload = b"two"
                    if outcome == "pass":
                        accept(home, None, "pin")
                        self.assertEqual(json.loads(official.read_text())["payload"], prior["payload"])
                    else:
                        with self.assertRaises((ValueError, SystemExit, sp.CalledProcessError)):
                            accept(home, None, "pin")
                        self.assertFalse(official.exists())
                    self.assertEqual(preview.exists(), outcome in ("busy", "slow", "pass"))

    def test_deferred_or_failed_acceptance_revokes_previous_pass(self):
        for status in (75, 1, 0):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as tmp:
                home = Path(tmp)
                receipt = home / "acceptance.json"
                receipt.write_text('{"status":"PASS"}')
                def fake(cmd, **kwargs):
                    if "scripts/install-session" in cmd:
                        (Path(kwargs["env"]["DESTDIR"]) / "picklede").write_bytes(b"fixture")
                    if "--expect" in cmd and status == 0:
                        Path(cmd[cmd.index("--evidence")+1]).write_text(json.dumps(dict(
                            status="PASS", mode="release", functional="PASS", performance="PASS",
                            fingerprint="pin", load=dict(ready=True, cpu=3, samples=[{"io": 0}]))))
                    return sp.CompletedProcess(cmd, status if "--expect" in cmd else 0)
                accept = guard["accept"]
                with patch.dict(accept.__globals__, HERE=home, candidate=lambda *_: "commit"), \
                        patch("subprocess.run", side_effect=fake), contextlib.redirect_stdout(io.StringIO()):
                    if status == 0:
                        accept(home, None, "pin")
                        self.assertEqual(json.loads(receipt.read_text())["status"], "PASS")
                    else:
                        with self.assertRaises(SystemExit if status == 75 else sp.CalledProcessError):
                            accept(home, None, "pin")
                        self.assertFalse(receipt.exists())


if __name__ == "__main__":
    unittest.main()
