#!/usr/bin/env python3
"""Check workspace/lockfile version consistency without Cargo (Python 3.11+).

This reads manifests only. It does not validate Rust code, binaries, release
artifacts, schema behavior, or distribution authorization.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import sys
import tomllib


def check_versions(root: Path) -> list[str]:
    manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    workspace = manifest["workspace"]
    version = workspace["package"]["version"]
    errors = []
    if version != "0.0.1":
        errors.append(f"workspace version must be 0.0.1, got {version!r}")
    for member in workspace["members"]:
        package = tomllib.loads(
            (root / member / "Cargo.toml").read_text(encoding="utf-8")
        )["package"]
        name = package["name"]
        if package.get("version") != {"workspace": True}:
            errors.append(f"{name}: version must inherit workspace.package.version")
        entries = [p for p in lock["package"] if p["name"] == name and "source" not in p]
        if len(entries) != 1:
            errors.append(f"{name}: expected exactly one local lockfile entry")
        elif entries[0]["version"] != version:
            errors.append(f"{name}: lockfile version differs from workspace {version}")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    try:
        errors = check_versions(args.root)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"version check failed: {error}", file=sys.stderr)
        return 1
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print("Workspace and local lockfile package versions agree: 0.0.1")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
