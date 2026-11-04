"""Prevent workflow parsing regressions from silently disabling Rust checks."""
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "check_workflows.py"
SPEC = importlib.util.spec_from_file_location("check_workflows", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
VALID = """name: Checks
on:
  push:
  pull_request:
  workflow_dispatch:
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - run: python -O script.py
"""


class WorkflowTests(unittest.TestCase):
    def test_on_key_preserved_and_all_triggers_present(self):
        self.assertEqual(MODULE.validate("ci.yml", VALID), [])
        data = MODULE.yaml.load(VALID, Loader=MODULE.UniqueKeyLoader)
        self.assertEqual(set(data["on"]), MODULE.REQUIRED_EVENTS)
        self.assertNotIn(True, data)

    def test_actual_unquoted_output_colon_regression_fails(self):
        text = VALID.replace("python -O script.py", "cargo test -p fileforge-core --locked output:: -- --nocapture")
        errors = MODULE.validate("ci.yml", text)
        self.assertEqual(len(errors), 1)
        self.assertIn("ci.yml:10:59:", errors[0])
        self.assertIn("invalid YAML: mapping values are not allowed here", errors[0])

    def test_quoted_command_and_block_scalar_pass(self):
        command = "cargo test -p fileforge-core --locked output:: -- --nocapture"
        self.assertEqual(MODULE.validate("ci.yml", VALID.replace("python -O script.py", f'"{command}"')), [])
        self.assertEqual(MODULE.validate("ci.yml", VALID.replace("python -O script.py", f"|\n          {command}")), [])

    def test_duplicate_jobs_rejected(self):
        errors = MODULE.validate("ci.yml", VALID + "jobs: {}\n")
        self.assertEqual(errors, ["ci.yml:11:1: invalid YAML: duplicate key 'jobs'"])

    def test_missing_each_required_trigger_fails(self):
        for event in MODULE.REQUIRED_EVENTS:
            with self.subTest(event=event):
                self.assertEqual(MODULE.validate("ci.yml", VALID.replace(f"  {event}:\n", "")), [f"ci.yml: missing required trigger '{event}'"])

    def test_empty_jobs_and_invalid_step_fail(self):
        self.assertEqual(MODULE.validate("ci.yml", VALID[:VALID.index("jobs:")] + "jobs: {}\n"), ["ci.yml: 'jobs' must be a non-empty mapping"])
        self.assertEqual(MODULE.validate("ci.yml", VALID.replace("run: python -O script.py", "run: [wrong]")), ["ci.yml: job 'test' step 1 run must be a non-empty string"])

    def test_self_workflow_included_and_optimized_cli_exit_status(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            directory = root / ".github" / "workflows"
            directory.mkdir(parents=True)
            for name in MODULE.REQUIRED_FILES:
                (directory / name).write_text(VALID, encoding="utf-8")
            good = subprocess.run([sys.executable, "-O", str(SCRIPT), "--root", str(root)], capture_output=True, text=True)
            self.assertEqual(good.returncode, 0, good.stderr)
            self.assertIn("2 YAML workflows checked", good.stdout)
            (directory / "docs-integrity.yml").write_text("jobs: [\n", encoding="utf-8")
            bad = subprocess.run([sys.executable, "-O", str(SCRIPT), "--root", str(root)], capture_output=True, text=True)
            self.assertEqual(bad.returncode, 1)
            self.assertIn("docs-integrity.yml", bad.stderr)
            self.assertIn("invalid YAML", bad.stderr)

    def test_required_workflow_missing(self):
        with tempfile.TemporaryDirectory() as temporary:
            errors, count = MODULE.check(Path(temporary))
            self.assertEqual(count, 0)
            self.assertEqual(errors, [
                ".github/workflows/ci.yml: required workflow is missing",
                ".github/workflows/docs-integrity.yml: required workflow is missing",
            ])


if __name__ == "__main__":
    unittest.main()
