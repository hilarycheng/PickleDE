"""Negative controls for the externally pinned test runner."""
from pathlib import Path
import runpy
import os
import subprocess as sp
import tempfile
import unittest

guard = runpy.run_path(str(Path(__file__).resolve().parents[2] / "scripts/verify-rules"))


class Integrity(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for path in ("Cargo.toml", "Cargo.lock", "build.rs", "scripts/verify-rules",
                     "tests/hard_rules/focus.rs", "tests/workloads.py", "src/clipboard.rs"):
            file = self.root / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("original\n")
        self.source = self.root / "src/clipboard.rs"
        self.source.write_text("const MAX_MIB: u8 = 16;\n#[test]\nfn cap() {\n    assert!(bounded());\n}\n")
        self.pin = guard["fingerprint"](self.root)
        self.verify = lambda: guard["verify_pin"](self.root, self.pin)

    def test_sp12_build_and_test_children_inherit_one_cpu_and_reject_ranges(self):
        wrapper = Path(__file__).resolve().parents[2] / "scripts/single-cpu"
        cpu = str(min(os.sched_getaffinity(0)))
        env = dict(os.environ, PICKLEDE_CPU=cpu, CARGO_BUILD_JOBS="3", RUST_TEST_THREADS="3")
        cmd = [wrapper, "/usr/bin/python3", "-I", "-c",
               "import os; print(*os.sched_getaffinity(0), os.environ['CARGO_BUILD_JOBS'], os.environ['RUST_TEST_THREADS'])"]
        self.assertEqual(sp.check_output(cmd, env=env, text=True).strip(), f"{cpu} 1 1")
        for invalid in ("0-1", "0,1"):
            result = sp.run(cmd, env=dict(env, PICKLEDE_CPU=invalid), capture_output=True)
            self.assertNotEqual(result.returncode, 0)

    def test_sp12_benchmark_worker_cannot_reset_affinity(self):
        wrapper = Path(__file__).resolve().parents[2] / "scripts/single-cpu"
        guard_path = Path(__file__).with_name("single_cpu.py")
        code = """
import os
import runpy
import subprocess
import sys
cpu = runpy.run_path(sys.argv[1])["lock_cpu"]()
assert len(cpu) == 1
worker = subprocess.run(["/usr/bin/python3", "-I", "-c",
    "import os; os.sched_setaffinity(0, os.sched_getaffinity(0))"], capture_output=True)
assert worker.returncode != 0 and b"PermissionError" in worker.stderr
"""
        sp.run([wrapper, "/usr/bin/python3", "-I", "-c", code, str(guard_path)], check=True)

    def test_ac01_ac10_reject_changed_runner_rules_and_workload(self):
        for path in ("scripts/verify-rules", "tests/hard_rules/focus.rs", "tests/workloads.py"):
            file = self.root / path
            original = file.read_bytes()
            with self.subTest(path=path), self.assertRaises(ValueError):
                file.write_bytes(b"changed")
                self.verify()
            file.write_bytes(original)
        (self.root / "tests/hard_rules/focus.rs").unlink()
        with self.assertRaises(ValueError):
            self.verify()

    def test_ac02_ac03_ac12_reject_relaxed_limits_and_weakened_tests(self):
        original = self.source.read_text()
        for old, new in [("16", "64"), ("bounded()", "true"), ("#[test]", "#[test]\n#[ignore]")]:
            self.source.write_text(original.replace(old, new))
            with self.subTest(change=new), self.assertRaises(ValueError):
                self.verify()

    def test_production_changes_do_not_require_repinning_tests(self):
        with self.source.open("a") as output:
            output.write("fn bounded() -> bool { true }\n")
        self.verify()

    def test_ac12_reject_missing_inventory(self):
        for incomplete in ("", "one: test\n", "one: test\none: test\n"):
            with self.assertRaises(ValueError):
                guard["inventory"](incomplete)

    def test_ac12_ac15_only_passed_tests_count(self):
        fixture = guard["FIXTURE"]
        names = {"first", "second", fixture}
        report = (f"test first ... ok\ntest second ... ok\ntest {fixture} ... ignored, fixture\n"
                  "test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out;\n")
        check = guard["check_results"]
        check(names, report)
        for old, new in [("second ... ok", "second ... ignored"), ("second", "first"),
                         ("test first ... ok\n", ""), ("second ... ok", "second ... FAILED"),
                         ("0 filtered", "1 filtered"), ("1 ignored", "0 ignored")]:
            with self.subTest(change=new), self.assertRaises(ValueError):
                check(names, report.replace(old, new))


if __name__ == "__main__":
    unittest.main()
