#!/usr/bin/env bash
set -e

source "$HOME/miwork-ci/tools/enter-environment.sh" arm64
export FILEFORGE_PREPARED_RUST=1
export CARGO_BUILD_JOBS=1
export CARGO_HOME="$CI_PROJECT_DIR/target/gitlab-ci/cargo"
export TMPDIR="$CI_PROJECT_DIR/target/gitlab-ci/tmp"
mkdir -p "$TMPDIR"
for python in "${FILEFORGE_PYTHON:-python3}" python3.13 python3.12 python3.11 /opt/homebrew/bin/python3; do
  if command -v "$python" >/dev/null && "$python" -c 'import tomllib' 2>/dev/null; then
    exec "$python" -B scripts/gitlab_build.py "${FILEFORGE_TASK:-package}"
  fi
done
# The shared M1 may only have Apple's system Python. Keep the fallback in this checkout.
tool_dir="$CI_PROJECT_DIR/target/gitlab-ci/python"
mkdir -p "$tool_dir"
asset='20261110/cpython-3.12.16+20261110-aarch64-apple-darwin-install_only_stripped.tar.gz'
mirror="https://registry.npmmirror.com/-/binary/python-build-standalone/$asset"
upstream="https://github.com/astral-sh/python-build-standalone/releases/download/$asset"
sha='2f11b8aa3726bdbd87dd9eb76568412faddf4f47e26913fa45d6a2e424972acd'
archive="$tool_dir/cpython.tar.gz"
download=(--proto '=https' --tlsv1.2 --fail --silent --show-error --location --connect-timeout 10)
curl "${download[@]}" --max-time 45 -o "$archive" "$mirror" ||
  curl "${download[@]}" --max-time 90 -o "$archive" "$upstream"
printf '%s  %s\n' "$sha" "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$tool_dir"
exec "$tool_dir/python/bin/python3.12" -B scripts/gitlab_build.py "${FILEFORGE_TASK:-package}"
