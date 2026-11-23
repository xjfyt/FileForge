#!/usr/bin/env bash
set -e

source "$HOME/miwork-ci/tools/enter-environment.sh" arm64
export FILEFORGE_PREPARED_RUST=1
export CARGO_BUILD_JOBS=1
export CARGO_HOME="$CI_PROJECT_DIR/target/gitlab-ci/cargo"
export TMPDIR="$CI_PROJECT_DIR/target/gitlab-ci/tmp"
mkdir -p "$TMPDIR"
for python in python3.12 python3.11 python3; do
  if command -v "$python" >/dev/null && "$python" -c 'import tomllib' 2>/dev/null; then
    exec "$python" -B scripts/gitlab_build.py package
  fi
done
# The shared M1 may only have Apple's system Python. Keep the fallback in this checkout.
tool_dir="$CI_PROJECT_DIR/target/gitlab-ci/python"
mkdir -p "$tool_dir"
url='https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-aarch64-apple-darwin-install_only_stripped.tar.gz'
sha='2f11b8aa3726bdbd87dd9eb76568412faddf4f47e26913fa45d6a2e424972acd'
archive="$tool_dir/cpython.tar.gz"
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
  --connect-timeout 10 --max-time 120 --retry 1 --retry-max-time 120 -o "$archive" "$url"
printf '%s  %s\n' "$sha" "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$tool_dir"
exec "$tool_dir/python/bin/python3.12" -B scripts/gitlab_build.py package
