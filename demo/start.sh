#!/bin/sh
set -eu
DEMO_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd -P)
cd "$DEMO_ROOT"
if [ -z "${FILEFORGE_BIN:-}" ]; then
  # Cargo checks source freshness, avoiding stale validation/release binaries.
  cargo build --locked -p fileforge-cli --features native-webp,mcp --target-dir target/demo-build
  FILEFORGE_BIN="$DEMO_ROOT/target/demo-build/debug/fileforge"
fi
export FILEFORGE_BIN
DEMO_PYTHON="$DEMO_ROOT/target/demo-venv/bin/python"
if [ ! -x "$DEMO_PYTHON" ]; then
  DEMO_BASE_PYTHON="${FILEFORGE_DEMO_PYTHON:-}"
  if [ -z "$DEMO_BASE_PYTHON" ]; then
    for candidate in python3.12 python3.11 python3.14 python3.13 python3; do
      if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c 'import sys; assert sys.version_info >= (3, 10)' >/dev/null 2>&1; then
        DEMO_BASE_PYTHON="$candidate"
        break
      fi
    done
  fi
  if [ -z "$DEMO_BASE_PYTHON" ]; then
    echo "需要 Python 3.10+；可通过 FILEFORGE_DEMO_PYTHON 指定。" >&2
    exit 1
  fi
  "$DEMO_BASE_PYTHON" -m venv "$DEMO_ROOT/target/demo-venv"
fi
if ! "$DEMO_PYTHON" -c 'import importlib.util; assert all(importlib.util.find_spec(n) for n in ["streamlit", "streamlit_pdf", "openpyxl"])' >/dev/null 2>&1; then
  "$DEMO_PYTHON" -m pip install -r demo/requirements.txt
fi
exec "$DEMO_PYTHON" -m streamlit run demo/app.py --server.address 127.0.0.1 --server.port 8765 --server.headless true --server.maxUploadSize 64 --browser.gatherUsageStats false --server.runOnSave true --client.toolbarMode minimal --theme.primaryColor "#315b48" --theme.backgroundColor "#f4f6f2" --theme.secondaryBackgroundColor "#ffffff" --theme.textColor "#263c30" "$@"
