#!/usr/bin/env bash
set -e

source "$HOME/miwork-ci/tools/enter-environment.sh" arm64
for python in python3.12 python3.11 python3; do
  if command -v "$python" >/dev/null && "$python" -c 'import tomllib' 2>/dev/null; then
    exec "$python" -B scripts/gitlab_build.py package
  fi
done
echo 'Install Python 3.11 or later on the macOS runner' >&2
exit 1
