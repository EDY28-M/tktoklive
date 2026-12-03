#!/usr/bin/env bash
# One command to bring up Valentina: repair assets, restart clean, start the orchestrator, open the studio with audio.
#   ./scripts/up.sh          start (default)
#   ./scripts/up.sh stop     stop everything
set -u
cd "$(dirname "$0")/.."

URL="http://127.0.0.1:7878/"
LOG=".valentina/orchestrator.log"
MODEL="web/assets/valentina_rigged.glb"
MODEL_SRC="avatar-pipeline/export/valentina_rigged_browfix.glb"
CHROME="/Applications/Google Chrome.app"
PROFILE="$HOME/.valentina-chrome"

stop_all() {
  pkill -f target/debug/orchestrator 2>/dev/null
  pkill -f "node mirror.ts" 2>/dev/null
  pkill -f "live-bridge/src/index.mjs" 2>/dev/null
  sleep 1
}

if [ "${1:-}" = "stop" ]; then
  stop_all
  echo "Valentina stopped."
  exit 0
fi

# 1. Avatar model: a ~133-byte file is a Git LFS pointer, not the real GLB.
model_size=$(stat -f %z "$MODEL" 2>/dev/null || echo 0)
[ "$model_size" -lt 100000 ] && [ -f "$MODEL_SRC" ] && cp "$MODEL_SRC" "$MODEL" && echo "Avatar model restored from $MODEL_SRC"
model_size=$(stat -f %z "$MODEL" 2>/dev/null || echo 0)
[ "$model_size" -lt 100000 ] && echo "ERROR: $MODEL is missing or an LFS pointer and $MODEL_SRC is not available." && exit 1

# 2. Keys
[ -f .env ] || { echo "ERROR: .env is missing (copy .env.example and add the keys)."; exit 1; }

# 3. Clean restart
stop_all
mkdir -p .valentina

# 4. Build + start the orchestrator (it starts the portal mirror itself)
cargo build -p orchestrator || { echo "ERROR: build failed."; exit 1; }
nohup cargo run -q -p orchestrator > "$LOG" 2>&1 &

# 5. Wait until the studio answers (max ~60 s)
for _ in $(seq 1 60); do
  curl -s -o /dev/null -m 1 "$URL" && break
  sleep 1
done
curl -s -o /dev/null -m 1 "$URL" || { echo "ERROR: the server did not start. See $LOG"; tail -n 20 "$LOG"; exit 1; }

# The live chat bridge (TikTok/Twitch) is owned by the orchestrator: it starts it when a source is saved in /config or
# configured in .env, and stops it on exit. Keep the pkill in stop_all so a manual bridge never survives a restart.

# 6. Open the studio. A dedicated Chrome profile with autoplay allowed makes the voice play without a first click.
if [ -d "$CHROME" ]; then
  open -n -a "$CHROME" --args --user-data-dir="$PROFILE" --autoplay-policy=no-user-gesture-required "$URL"
else
  open "$URL"
fi

echo "Valentina is up: $URL   (config: ${URL}config, OBS: ${URL}stage)"
echo "Logs: tail -f $LOG        Stop: ./scripts/up.sh stop"
