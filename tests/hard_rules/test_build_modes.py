"""BG01–BG14. Exercise the real entry points with isolated packaging dependencies."""
import contextlib
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
guard = runpy.run_path(str(ROOT / "scripts/rule-guard"))
runner = runpy.run_path(str(ROOT / "scripts/verify-rules"))


class Modes(unittest.TestCase):
    def test_bg01_bg06_bg07_bg09_bg10_packages(self):
        for flag, mode in [([], "dev"), (["--dev"], "dev"), (["--preview"], "preview"),
                           (["--release"], "release")]:
            for fail in (1, 2, 0):
                with self.subTest(flag=flag, blocked_at=fail), tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    scripts = root / "scripts"
                    scripts.mkdir()
                    package = shutil.copy2(ROOT / "scripts/package-session", scripts)
                    shutil.copy2(ROOT / "Cargo.toml", root)
                    external = root / ".local/share/picklede/rules/rule-guard"
                    external.parent.mkdir(parents=True)
                    # Capture metadata only. Never build an archive or use a real receipt.
                    for path, body in [
                        (external, 'echo "$@" >> calls\ntest "$(wc -l < calls)" != "$BLOCK"'),
                        (scripts / "install-session", 'mkdir -p "$DESTDIR/opt/PickleDE/bin"'),
                        (scripts / "dpkg-deb", 'for arg do if test -f "$arg/DEBIAN/control"; then '
                         'cp "$arg/DEBIAN/control" control; fi; done\ntouch "$arg"')]:
                        path.write_text("#!/bin/sh\nset -e\n" + body + "\n")
                        path.chmod(0o700)
                    # Redirect the publisher's private temporary directory into the fixture.
                    original = tempfile.mkdtemp

                    def local(*args, **kwargs):
                        if len(args) == 3:
                            return original(args[0], args[1], tmp)
                        kwargs["dir"] = tmp
                        return original(*args, **kwargs)

                    code = 0
                    output = io.StringIO()
                    with contextlib.ExitStack() as stack:
                        stack.enter_context(contextlib.chdir(root))
                        stack.enter_context(patch("sys.argv", [str(package), *flag]))
                        stack.enter_context(patch.dict(os.environ, {
                            "HOME": tmp, "BLOCK": str(fail), "PATH": f"{scripts}:/usr/bin:/bin"}))
                        stack.enter_context(patch("tempfile.mkdtemp", side_effect=local))
                        stack.enter_context(contextlib.redirect_stdout(output))
                        stack.enter_context(contextlib.redirect_stderr(output))
                        try:
                            runpy.run_path(str(package), run_name="__main__")
                        except SystemExit as error:
                            code = error.code
                    calls = (root / "calls").read_text().splitlines() if (root / "calls").exists() else []
                    check = "--check-" + mode
                    self.assertEqual(calls[:1], [check])
                    self.assertEqual(len(calls), fail or 2)
                    if fail != 1:
                        self.assertTrue(calls[1].startswith(check + " --stage "))
                    self.assertEqual(bool(code), bool(fail))
                    files = list(root.rglob("*.deb"))
                    if fail:
                        self.assertEqual(files, [])
                        continue
                    self.assertTrue(files)
                    control = (root / "control").read_text()
                    version = next(s.split()[1] for s in control.splitlines() if s.startswith("Version:"))
                    if mode == "release":
                        self.assertNotIn("~", version)
                        self.assertIn("X-PickleDE-Performance: PASS", control)
                    else:
                        self.assertIn("~" + mode, version)
                        self.assertIn("X-PickleDE-Performance: NOT RUN", control)

    def test_bg02_bg03_bg14_target_selection(self):
        self.assertTrue("target_tests" in guard, "Missing protected change-to-test mapping")
        select = guard["target_tests"]
        paths = ["rust/launcher/src/picker.rs", "rust/notifications/src/display.rs",
                 "rust/greeter/src/input.rs", "rust/preferences/src/main.rs",
                 "rust/tools/src/main.rs", "src/input.rs"]
        groups = []
        for path in paths:
            group = set(select([path]))
            self.assertTrue(group, path)
            self.assertNotIn("preview", group)
            groups.append(group)
        self.assertNotEqual(groups[0], groups[1])
        with patch.dict(os.environ, TEST_FILTER="nothing", PICKLEDE_TARGET_TESTS="none"):
            self.assertEqual(set(select(paths)), set.union(*groups))
            with self.assertRaisesRegex(ValueError, "UNMAPPED"):
                select(paths + ["unknown/source.xyz"])
            self.assertEqual(select(["TASKS.md"]), [])

    def test_bg02_dev_executes_only_selected_units_and_rejects_incomplete_results(self):
        verify = runner["verify"]
        for results in (["launcher", "notifications"], ["launcher"], [], ["launcher", "launcher"]):
            with self.subTest(results=results), tempfile.TemporaryDirectory() as tmp:
                requested = ["launcher", "notifications"]
                calls = []

                def units(targets):
                    calls.append(list(targets))
                    return results

                def forbidden(*args, **kwargs):
                    self.fail("Dev invoked a full suite or performance workload")

                record = dict(mode="dev", targets=requested.copy())
                with patch.dict(verify.__globals__, verify_pin=lambda *_: None, run_target_tests=units,
                                run_suite=forbidden, run_workload=forbidden), patch("subprocess.run", forbidden):
                    if results == requested:
                        self.assertEqual(verify(Path(tmp), "pin", record), "DEV_PASS")
                        self.assertEqual(record["performance"], "NOT RUN")
                        self.assertEqual(record["passed"], results)
                    else:
                        with self.assertRaises(ValueError):
                            verify(Path(tmp), "pin", record)
                    self.assertEqual(calls, [requested])

    def test_bg08_bg13_dev_receipt(self):
        check = guard["require_pass"]
        with tempfile.TemporaryDirectory() as tmp, patch.dict(check.__globals__, HERE=Path(tmp)):
            stage = Path(tmp) / "stage"
            stage.mkdir()
            binary = stage / "bin"
            binary.write_bytes(b"tested")
            record = dict(mode="dev", status="DEV_PASS", performance="NOT RUN", commit="a",
                          fingerprint="pin", payload=guard["payload_digest"](stage),
                          targets=["launcher"], passed=["launcher"], functional="TARGET_PASS")
            receipt = Path(tmp) / "dev.json"
            receipt.write_text(json.dumps(record))
            check("a", "pin", stage, dev=True)
            for change in (dict(commit="b"), dict(fingerprint="new"), dict(performance="PASS"),
                           dict(passed=[]), dict(targets=[]), dict(status="FAIL"), dict(payload="bad")):
                receipt.write_text(json.dumps(dict(record, **change)))
                with self.assertRaises(ValueError):
                    check("a", "pin", stage, dev=True)
            receipt.write_text(json.dumps(record))
            binary.write_bytes(b"untested")
            with self.assertRaises(ValueError):
                check("a", "pin", stage, dev=True)

    def test_bg11_bg12_silent_success_actionable_failure(self):
        run = runner["recorded_run"]
        for fail in (True, False):
            def verify(release, expected, record):
                os.write(1, b"passing test noise\n")
                os.write(2, b"subprocess noise\n")
                if fail:
                    raise ValueError("NT07 expected notice, got editor at focus.rs:42")
                return "PASS"
            output = io.StringIO()
            with tempfile.TemporaryDirectory() as tmp, patch.dict(run.__globals__, verify=verify), \
                    contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
                try:
                    rc = run(Path(tmp), "pin", Path(tmp) / "log")
                except ValueError as error:
                    print(error)
                    rc = 1
                if fail:
                    self.assertNotEqual(rc, 0)
                    self.assertIn("NT07 expected notice, got editor at focus.rs:42", output.getvalue())
                    self.assertNotIn("noise", output.getvalue())
                    record = json.loads((Path(tmp) / "log").read_text())
                    details = Path(record["log"]).read_text()
                    self.assertIn("passing test noise", details)
                    self.assertIn("subprocess noise", details)
                else:
                    self.assertEqual(rc, 0)
                    self.assertEqual(output.getvalue(), "")


if __name__ == "__main__":
    unittest.main()
