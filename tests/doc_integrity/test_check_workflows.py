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
    tags:
      - "**"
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

    def test_host_runtime_requires_manual_dispatch_only(self):
        name = ".github/workflows/host-runtime.yml"
        manual = VALID.replace('  push:\n    tags:\n      - "**"\n', '')
        self.assertEqual(MODULE.validate(name, manual), [])
        self.assertIn("missing required trigger 'push'", MODULE.validate("ci.yml", manual)[0])
        for text in (VALID, manual.replace("workflow_dispatch:", "push:"),
                     manual.replace("workflow_dispatch:", "workflow_dispatch:\n  schedule:"),
                     manual.replace("on:\n  workflow_dispatch:", "on: push")):
            with self.subTest(text=text):
                self.assertIn("manual dispatch only", MODULE.validate(name, text)[0])
        self.assertTrue(MODULE.validate(name, manual.replace("runs-on:", "no-runner:")))

    def test_actual_unquoted_output_colon_regression_fails(self):
        text = VALID.replace("python -O script.py", "cargo test -p fileforge-core --locked output:: -- --nocapture")
        errors = MODULE.validate("ci.yml", text)
        self.assertEqual(len(errors), 1)
        self.assertIn("ci.yml:11:59:", errors[0])
        self.assertIn("invalid YAML: mapping values are not allowed here", errors[0])

    def test_quoted_command_and_block_scalar_pass(self):
        command = "cargo test -p fileforge-core --locked output:: -- --nocapture"
        self.assertEqual(MODULE.validate("ci.yml", VALID.replace("python -O script.py", f'"{command}"')), [])
        self.assertEqual(MODULE.validate("ci.yml", VALID.replace("python -O script.py", f"|\n          {command}")), [])

    def test_duplicate_jobs_rejected(self):
        errors = MODULE.validate("ci.yml", VALID + "jobs: {}\n")
        self.assertEqual(errors, ["ci.yml:12:1: invalid YAML: duplicate key 'jobs'"])

    def test_missing_each_required_trigger_fails(self):
        for event in MODULE.REQUIRED_EVENTS:
            with self.subTest(event=event):
                block = '  push:\n    tags:\n      - "**"\n' if event == "push" else f"  {event}:\n"
                self.assertEqual(MODULE.validate("ci.yml", VALID.replace(block, "")), [f"ci.yml: missing required trigger '{event}'"])

    def test_extra_automatic_triggers_rejected(self):
        for event in ("pull_request", "pull_request_target", "schedule", "release", "workflow_run", "create"):
            with self.subTest(event=event):
                text = VALID.replace("  workflow_dispatch:\n", f"  workflow_dispatch:\n  {event}:\n")
                self.assertEqual(MODULE.validate("ci.yml", text), [
                    f"ci.yml: trigger '{event}' is not allowed; use tag pushes or manual dispatch"
                ])

    def test_unfiltered_branch_or_restricted_tag_pushes_rejected(self):
        filters = (
            "", " {}", " [tags]",
            "\n    branches: ['**']",
            "\n    tags: ['**']\n    branches: [main]",
            "\n    tags: ['**']\n    branches-ignore: [main]",
            "\n    tags-ignore: [draft]",
            "\n    tags: []", "\n    tags: '**'",
            "\n    tags: ['*']", "\n    tags: ['v*']",
            "\n    tags: ['**', '!draft/**']",
            "\n    tags: ['**']\n    paths: ['src/**']",
        )
        for push_filter in filters:
            with self.subTest(push_filter=push_filter):
                text = VALID.replace('  push:\n    tags:\n      - "**"\n', f"  push:{push_filter}\n")
                self.assertEqual(MODULE.validate("ci.yml", text), [
                    "ci.yml: push must contain only tags: ['**'] (all tags, no branch pushes)"
                ])

    def test_non_mapping_events_rejected(self):
        for events in ("push", "[push, workflow_dispatch]", "null"):
            with self.subTest(events=events):
                text = VALID.replace('on:\n  push:\n    tags:\n      - "**"\n  workflow_dispatch:', f"on: {events}")
                self.assertEqual(MODULE.validate("ci.yml", text), [
                    "ci.yml: 'on' must map tag-only push and workflow_dispatch triggers"
                ])

    def test_manual_dispatch_inputs_allowed(self):
        text = VALID.replace("  workflow_dispatch:\n", "  workflow_dispatch:\n    inputs:\n      note:\n        type: string\n")
        self.assertEqual(MODULE.validate("ci.yml", text), [])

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

    def test_runner_context_in_job_env_rejected(self):
        expressions = [
            "${{ runner.arch }}", "prefix-${{runner.os}}",
            "${{ runner['arch'] }}", "${{ toJSON(runner) }}",
            "${{ matrix.arch || runner.arch }}", "${{ RUNNER.arch }}",
            "${{ format('}}', runner.arch) }}",
            "${{ 'runner.arch' }}-${{ runner.arch }}",
        ]
        for expression in expressions:
            with self.subTest(expression=expression):
                text = VALID.replace("    steps:\n", f"    env:\n      ARCH: {expression}\n    steps:\n")
                self.assertEqual(MODULE.validate("ci.yml", text), [
                    "ci.yml: job 'test' env 'ARCH': runner context is not available in job-level env; move it to step-level env"
                ])

    def test_literal_runner_names_and_allowed_job_contexts_pass(self):
        expressions = [
            "runner.arch", "${{ 'runner.arch' }}",
            "${{ format('runner.arch: {0}', matrix.arch) }}",
            "${{ 'it''s runner.arch' }}", "${{ matrix.runner }}",
            "${{ matrix . runner }}", "${{ matrix['runner'] }}",
            "${{ matrix.arch }}", "${{ github.sha }}",
        ]
        for expression in expressions:
            with self.subTest(expression=expression):
                # A block scalar keeps colons in expression string literals valid YAML.
                text = VALID.replace("    steps:\n", f"    env:\n      ARCH: |\n        {expression}\n    steps:\n")
                self.assertEqual(MODULE.validate("ci.yml", text), [])

    def test_runner_context_allowed_in_step_env_and_run(self):
        text = VALID.replace("      - run: python -O script.py", "      - run: echo ${{ runner.arch }}\n        env:\n          ARCH: ${{ runner.arch }}")
        self.assertEqual(MODULE.validate("ci.yml", text), [])

    def test_runner_context_job_env_optimized_cli_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            directory = root / ".github" / "workflows"
            directory.mkdir(parents=True)
            for name in MODULE.REQUIRED_FILES:
                (directory / name).write_text(VALID, encoding="utf-8")
            invalid = VALID.replace("    steps:\n", "    env:\n      ARCH: ${{ runner.arch }}\n    steps:\n")
            (directory / "ci.yml").write_text(invalid, encoding="utf-8")
            result = subprocess.run([sys.executable, "-O", str(SCRIPT), "--root", str(root)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn("runner context is not available in job-level env", result.stderr)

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
