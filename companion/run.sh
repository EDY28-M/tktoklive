#!/usr/bin/env bash
# Brings the floating presenter up without the orchestrator handling it (normally the orchestrator starts it).
set -euo pipefail
cd "$(dirname "$0")"
APP="build/Valentina Companion.app"
BIN="$APP/Contents/MacOS/ValentinaCompanion"
if [ ! -x "$BIN" ]; then
  ./build.sh
fi
if pgrep -f "MacOS/ValentinaCompanion" >/dev/null 2>&1; then
  echo "Valentina is already floating."
  exit 0
fi
mkdir -p ../.valentina
nohup "$BIN" --url "http://127.0.0.1:7878/stage?companion=1&transparent=1&frame=medium" \
  >> ../.valentina/companion.log 2>&1 &
echo "Valentina is floating in the menu bar."
