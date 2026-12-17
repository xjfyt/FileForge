#!/usr/bin/env python3
"""Validate workflow YAML syntax and FileForge's required CI structure.

Requires PyYAML==6.0.3. This is not a full GitHub Actions schema validator:
Trigger policy and runner context in job-level env are checked; other expressions,
action inputs, and runner execution still require native CI. CI runs only on tag pushes or manual dispatch.
The host runtime packaging workflow is manual-only.
BaseLoader deliberately preserves `on` as text (YAML 1.1 boolean coercion would
otherwise silently rename this GitHub Actions key). No YAML objects execute.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

import yaml

REQUIRED_FILES = {"ci.yml", "docs-integrity.yml"}
REQUIRED_EVENTS = {"push", "workflow_dispatch"}


class UniqueKeyLoader(yaml.BaseLoader):
    """Reject duplicate keys instead of silently retaining only the final value."""

    def construct_mapping(self, node, deep=False):
        mapping = {}
        for key_node, value_node in node.value:
            key = self.construct_object(key_node, deep=deep)
            if not isinstance(key, str):
                raise yaml.constructor.ConstructorError(
                    None, None, "workflow mapping keys must be strings", key_node.start_mark
                )
            if key in mapping:
                raise yaml.constructor.ConstructorError(
                    None, None, f"duplicate key {key!r}", key_node.start_mark
                )
            mapping[key] = self.construct_object(value_node, deep=deep)
        return mapping



# GitHub context availability: runner is unavailable in jobs.<job_id>.env,
# but allowed in jobs.<job_id>.steps.env and steps.run.
# https://docs.github.com/en/actions/reference/workflows-and-actions/contexts#context-availability
EXPRESSION = re.compile(r"\$\{\{((?:'(?:[^']|'')*'|(?!\}\}).)*?)\}\}", re.S)
EXPRESSION_TOKEN = re.compile(r"'(?:[^']|'')*'|[A-Za-z_][A-Za-z_0-9-]*|[^\s]")


def uses_runner_context(value: str) -> bool:
    """Recognize runner references, not quoted strings or another object's key.

    This deliberately does not validate expression syntax or all context rules.
    Single-quoted expression literals (including doubled-quote escapes) remain
    whole tokens, so text such as 'runner.arch' or '}}' cannot confuse the check.
    """
    for expression in EXPRESSION.finditer(value):
        previous = None
        for match in EXPRESSION_TOKEN.finditer(expression[1]):
            token = match[0]
            if token.lower() == "runner" and previous != ".":
                return True
            previous = token
    return False


def validate(name: str, text: str) -> list[str]:
    try:
        document = yaml.load(text, Loader=UniqueKeyLoader)
    except yaml.YAMLError as error:
        mark = getattr(error, "problem_mark", None)
        location = f":{mark.line + 1}:{mark.column + 1}" if mark else ""
        problem = getattr(error, "problem", type(error).__name__)
        return [f"{name}{location}: invalid YAML: {problem}"]
    errors = []
    if not isinstance(document, dict):
        return [f"{name}: workflow must be a mapping"]
    events = document.get("on")
    if name == ".github/workflows/host-runtime.yml":
        if not isinstance(events, dict) or set(events) != {"workflow_dispatch"}:
            errors.append(f"{name}: host runtime packaging requires manual dispatch only")
    elif not isinstance(events, dict):
        errors.append(f"{name}: 'on' must map tag-only push and workflow_dispatch triggers")
    else:
        for event in sorted(REQUIRED_EVENTS - events.keys()):
            errors.append(f"{name}: missing required trigger {event!r}")
        for event in sorted(events.keys() - REQUIRED_EVENTS):
            errors.append(f"{name}: trigger {event!r} is not allowed; use tag pushes or manual dispatch")
        if "push" in events and events["push"] != {"tags": ["**"]}:
            errors.append(f"{name}: push must contain only tags: ['**'] (all tags, no branch pushes)")
    jobs = document.get("jobs")
    if not isinstance(jobs, dict) or not jobs:
        errors.append(f"{name}: 'jobs' must be a non-empty mapping")
        return errors
    for job_id, job in jobs.items():
        label = f"{name}: job {job_id!r}"
        if not isinstance(job, dict):
            errors.append(f"{label} must be a mapping")
            continue
        job_env = job.get("env", {})
        env_values = job_env.items() if isinstance(job_env, dict) else [(None, job_env)]
        for env_name, value in env_values:
            if isinstance(value, str) and uses_runner_context(value):
                env_label = "env" if env_name is None else f"env {env_name!r}"
                errors.append(f"{label} {env_label}: runner context is not available in job-level env; move it to step-level env")
        if "uses" in job:  # Reusable workflow jobs do not declare steps/runs-on.
            continue
        if not job.get("runs-on"):
            errors.append(f"{label} requires runs-on")
        steps = job.get("steps")
        if not isinstance(steps, list) or not steps:
            errors.append(f"{label} requires a non-empty steps list")
            continue
        for index, step in enumerate(steps, 1):
            step_label = f"{label} step {index}"
            if not isinstance(step, dict):
                errors.append(f"{step_label} must be a mapping")
                continue
            actions = [key for key in ("run", "uses") if key in step]
            if len(actions) != 1:
                errors.append(f"{step_label} requires exactly one of run or uses")
            elif not isinstance(step[actions[0]], str) or not step[actions[0]].strip():
                errors.append(f"{step_label} {actions[0]} must be a non-empty string")
    return errors


def check(root: Path) -> tuple[list[str], int]:
    directory = root / ".github" / "workflows"
    paths = sorted(set(directory.glob("*.yml")) | set(directory.glob("*.yaml")))
    names = {path.name for path in paths}
    errors = [f".github/workflows/{name}: required workflow is missing" for name in sorted(REQUIRED_FILES - names)]
    for path in paths:
        name = path.relative_to(root).as_posix()
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            errors.append(f"{name}: cannot read UTF-8 YAML ({type(error).__name__})")
            continue
        errors.extend(validate(name, text))
    return sorted(errors), len(paths)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    errors, count = check(args.root)
    if errors:
        print("Workflow integrity FAILED:", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1
    print(f"Workflow integrity passed ({count} YAML workflows checked).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
