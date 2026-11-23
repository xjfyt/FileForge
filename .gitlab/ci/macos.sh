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
echo 'Install Python 3.11 or later on the macOS runner' >&2
exit 1
