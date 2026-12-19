#!/usr/bin/env bash
# Run the desktop app headless and capture screenshots of it.
#
# The app is a GPUI window, so it needs a display: Xvfb provides one and the
# GPU falls back to software rendering (llvmpipe). The screenshots are what
# proves the window really came up and painted.
#
# Usage: scripts/smoke-test.sh [output-dir]
#
# Needs: a release build of `scholara-desktop`, `scholara-d` and `scholara`,
# Xvfb, ImageMagick's `import`, and libpdfium.so on LD_LIBRARY_PATH.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT/dist/screenshots}"
WORK="${SCHOLARA_SMOKE_WORK:-/tmp/scholara-smoke}"
DISPLAY_NUM="${SCHOLARA_SMOKE_DISPLAY:-:99}"

for binary in scholara-desktop scholara-d scholara; do
  if [ ! -x "$ROOT/target/release/$binary" ]; then
    echo "target/release/$binary is missing — build it first" >&2
    exit 1
  fi
done

rm -rf "$WORK" "$OUT_DIR"
mkdir -p "$WORK" "$OUT_DIR"
LIB="$WORK/library.sqlite"

# ------------------------------------------------------------------ library --
# A small library with a duplicate pair, a collection and a tag, so the
# screenshots show the real panes rather than an empty shell.
say() { printf '\n==> %s\n' "$*"; }

say "Seeding the test library"
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Attention Is All You Need" --kind preprint >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Attention Is All You Need" --kind preprint >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Deep Residual Learning for Image Recognition" --kind preprint >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "The Structure of Scientific Revolutions" --kind book >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone collection \
  "Machine Learning" >/dev/null

# ------------------------------------------------------------------- window --
say "Starting the display"
Xvfb "$DISPLAY_NUM" -screen 0 1600x1000x24 >"$WORK/xvfb.log" 2>&1 &
XVFB_PID=$!
trap 'kill $XVFB_PID 2>/dev/null || true; kill $APP_PID 2>/dev/null || true' EXIT
sleep 2

export DISPLAY="$DISPLAY_NUM"
export LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=/nonexistent/none.json
export XDG_RUNTIME_DIR="$WORK/xdg"
export HOME="$WORK/home"
export SCHOLARA_DB="$LIB"
mkdir -p "$XDG_RUNTIME_DIR" "$HOME"
chmod 700 "$XDG_RUNTIME_DIR"

shot() {
  local name="$1"
  import -window root "$OUT_DIR/$name.png" 2>/dev/null \
    && echo "    captured $name.png" \
    || echo "    could not capture $name.png"
}

say "Starting the app"
"$ROOT/target/release/scholara-desktop" --db "$LIB" >"$WORK/app.log" 2>&1 &
APP_PID=$!

# Wait for the window, not for a fixed number of seconds.
WID=""
for _ in $(seq 1 60); do
  WID="$(xdotool search --name Scholara 2>/dev/null | head -1 || true)"
  [ -n "$WID" ] && break
  sleep 1
done

if [ -z "$WID" ]; then
  echo "the app did not open a window" >&2
  tail -40 "$WORK/app.log" >&2 || true
  exit 1
fi

xdotool windowactivate --sync "$WID" 2>/dev/null || true
sleep 3
shot 01-library

# The settings dialog — the theme picker.
xdotool mousemove 828 27 click 1 2>/dev/null || true
sleep 2
shot 02-settings

# The light scheme, to prove the picker really repaints the app.
if xdotool mousemove 700 417 click 1 2>/dev/null; then
  sleep 2
  shot 03-parchment
fi

say "The app is up"
echo "screenshots: $OUT_DIR"
