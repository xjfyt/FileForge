#!/usr/bin/env python3
"""Execute a native full-image release-profile binary, without packaging it.

Python 3.11+. Capability flags are a smoke check, not a codec, minimum-OS,
license, runtime dependency, or release/distribution acceptance test.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tomllib


def validate(version_output, capabilities, expected_version):
    if version_output.strip() != f"fileforge {expected_version}":
        raise ValueError("release binary --version does not match Cargo.toml")
    if capabilities.get("version") != expected_version:
        raise ValueError("release capabilities version does not match Cargo.toml")
    for feature in ("png_processing", "jpeg_processing", "webp_processing"):
        if capabilities.get(feature, {}).get("available") is not True:
            raise ValueError(f"release capability missing: {feature}")
    if capabilities.get("webp_processing", {}).get("native_webp_available") is not True:
        raise ValueError("release capability missing: native WebP")
    if capabilities.get("mcp", {}).get("enabled") is not True:
        raise ValueError("release capability missing: MCP")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    manifest = Path(__file__).resolve().parents[1] / "Cargo.toml"
    with manifest.open("rb") as source:
        expected_version = tomllib.load(source)["workspace"]["package"]["version"]
    version = subprocess.run([str(binary), "--version"], check=True,
                             capture_output=True, encoding="utf-8", timeout=30).stdout
    result = subprocess.run([str(binary), "--json", "capabilities"], check=True,
                            capture_output=True, encoding="utf-8", timeout=30)
    validate(version, json.loads(result.stdout), expected_version)
    print(f"PASS: {binary.name} {expected_version}; PNG/JPEG/WebP, native WebP, MCP enabled")
    print("Smoke check only: no packaging, upload, or distribution approval.")


if __name__ == "__main__":
    main()
