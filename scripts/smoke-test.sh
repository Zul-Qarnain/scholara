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

# Real authors/years/DOIs, so the captures (library cards, inspector
# citation block) show a believable library instead of placeholders.
say "Seeding the test library"
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Attention Is All You Need" --kind preprint --year 2017 \
  --doi 10.48550/arXiv.1706.03762 \
  --author "Vaswani, Ashish" --author "Shazeer, Noam" \
  --author "Parmar, Niki" --author "Uszkoreit, Jakob" >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Attention Is All You Need" --kind preprint --year 2017 \
  --doi 10.48550/arXiv.1706.03762 \
  --author "Vaswani, Ashish" --author "Shazeer, Noam" \
  --author "Parmar, Niki" --author "Uszkoreit, Jakob" >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Deep Residual Learning for Image Recognition" --kind preprint --year 2016 \
  --doi 10.1109/CVPR.2016.90 \
  --author "He, Kaiming" --author "Zhang, Xiangyu" \
  --author "Ren, Shaoqing" --author "Sun, Jian" >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "The Structure of Scientific Revolutions" --kind book --year 1962 \
  --author "Kuhn, Thomas S." >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone collection \
  "Machine Learning" >/dev/null

# ------------------------------------------------------------------- window --
say "Starting the display"
Xvfb "$DISPLAY_NUM" -screen 0 1600x1000x24 >"$WORK/xvfb.log" 2>&1 &
XVFB_PID=$!
trap 'kill $XVFB_PID 2>/dev/null || true; kill $APP_PID 2>/dev/null || true' EXIT
sleep 2

export DISPLAY="$DISPLAY_NUM"
# There is no GPU on a CI runner, so the window has to be drawn by a
# software renderer. GPUI talks to Vulkan or GL: Mesa's lavapipe is the
# software Vulkan, and llvmpipe is the software GL. Both are installed by
# the workflow, and both are pointed at here.
export LIBGL_ALWAYS_SOFTWARE=1
export GALLIUM_DRIVER=llvmpipe
LAVAPIPE=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
if [ -f "$LAVAPIPE" ]; then
  export VK_ICD_FILENAMES="$LAVAPIPE"
fi
export XDG_RUNTIME_DIR="$WORK/xdg"
export HOME="$WORK/home"
export SCHOLARA_DB="$LIB"
mkdir -p "$XDG_RUNTIME_DIR" "$HOME"
chmod 700 "$XDG_RUNTIME_DIR"

shot() {
  local name="$1"
  # The screen is captured, then cut down to the app's own window: the
  # screen is bigger than the window, and the rest of it is black.
  import -window root "$OUT_DIR/.full-$name.png" 2>/dev/null || true
  if [ -f "$OUT_DIR/.full-$name.png" ] && convert "$OUT_DIR/.full-$name.png" \
      -crop "${WIDTH}x${HEIGHT}+${X}+${Y}" +repage "$OUT_DIR/$name.png" 2>/dev/null; then
    rm -f "$OUT_DIR/.full-$name.png"
    echo "    captured $name.png"
  else
    mv "$OUT_DIR/.full-$name.png" "$OUT_DIR/$name.png" 2>/dev/null || true
    echo "    captured $name.png (uncropped)"
  fi
}

say "Starting the app"
"$ROOT/target/release/scholara-desktop" --db "$LIB" >"$WORK/app.log" 2>&1 &
APP_PID=$!

# Wait for the window, not for a fixed number of seconds.
WID=""
for _ in $(seq 1 60); do
  WID="$(xdotool search --onlyvisible --name Scholara 2>/dev/null | head -1 || true)"
  [ -n "$WID" ] && break
  sleep 1
done

if [ -z "$WID" ]; then
  echo "the app did not open a window" >&2
  tail -40 "$WORK/app.log" >&2 || true
  exit 1
fi

# The window geometry, so the clicks do not depend on the screen size.
eval "$(xdotool getwindowgeometry --shell "$WID" 2>/dev/null || echo 'X=0 Y=0 WIDTH=1440 HEIGHT=900')"

# There is no window manager under Xvfb, so `windowactivate` is a no-op and
# the keyboard follows the pointer. The pointer is moved into the window and
# the focus is set explicitly, so the keys reach the app.
xdotool mousemove $((X + 60)) $((Y + 400)) 2>/dev/null || true
xdotool windowfocus --sync "$WID" 2>/dev/null || echo "    could not focus the window"
sleep 3
echo "    window ${WIDTH}x${HEIGHT} at ${X},${Y} (id $WID), focus $(xdotool getwindowfocus 2>/dev/null)"
shot 01-library

# The first paper in the list. The library starts under the tab bar (30 px)
# and its header (44 px), and the cards sit 16 px inside that, so the title
# of the first card is about 164 px below the top of the window. The
# sidebar is 248 px wide, so the click is to the right of it.
CARD_X=$((X + 320))
CARD_Y=$((Y + 164))
echo "    the first paper is at ${CARD_X},${CARD_Y}"
xdotool mousemove "$CARD_X" "$CARD_Y" click 1 2>/dev/null || true
sleep 2
shot 02-inspector

# The gear is the last thing in the top bar, so it sits against the right
# edge: 32 px wide, with 16 px of bar padding around it.
GEAR_X=$((X + WIDTH - 32))
GEAR_Y=$((Y + 28))
echo "    the gear is at ${GEAR_X},${GEAR_Y}"

# The Import button, measured from the rendered window: the gear is 32 px
# from the right edge, "Sync" 50 px, "Import" 64 px and "+ Add" 62 px, with
# 8 px of gap each. The palette button sits in front of them.
IMPORT_X=$((X + WIDTH - 150))
IMPORT_Y=$((Y + 28))

# The command palette button, the leftmost of the actions.
PALETTE_X=$((X + WIDTH - 280))
PALETTE_Y=$((Y + 28))

# The settings dialog is a 560 px panel centred in the workspace below the
# top bar, and the Parchment row is 185 px below the top of that panel.
# The "Use" label of the row is 498 px from the left edge of the panel.
PANEL_W=560
PANEL_H=492
PARCHMENT_X=$((X + (WIDTH - PANEL_W) / 2 + 498))
PARCHMENT_Y=$((Y + 56 + (HEIGHT - 56 - PANEL_H) / 2 + 185))

# The Zotero import dialog.
xdotool mousemove "$IMPORT_X" "$IMPORT_Y" click 1 2>/dev/null || true
sleep 2
shot 03-import

# The import dialog is closed again, so the command palette can open: the
# "Close" button sits at the bottom of the panel, measured from the rendered
# window.
IMPORT_CLOSE_X=$((X + 825))
IMPORT_CLOSE_Y=$((Y + 589))
echo "    the import dialog closes at ${IMPORT_CLOSE_X},${IMPORT_CLOSE_Y}"
xdotool mousemove "$IMPORT_CLOSE_X" "$IMPORT_CLOSE_Y" click 1 2>/dev/null || true
sleep 1

# The settings dialog, with the theme picker. This one is a real check: the
# mouse does not need the window to be focused, so if the click lands the
# dialog has to be on the screen.
xdotool mousemove "$GEAR_X" "$GEAR_Y" click 1 2>/dev/null || true
sleep 2
shot 04-settings

# The light scheme, to prove the picker really repaints the app.
xdotool mousemove "$PARCHMENT_X" "$PARCHMENT_Y" click 1 2>/dev/null || true
sleep 2
shot 05-parchment

# The settings dialog is closed again, so the command palette can open: the
# "Close" button sits at the bottom of the panel, measured from the rendered
# window.
SETTINGS_CLOSE_X=$((X + 905))
SETTINGS_CLOSE_Y=$((Y + 698))
echo "    the settings dialog closes at ${SETTINGS_CLOSE_X},${SETTINGS_CLOSE_Y}"
xdotool mousemove "$SETTINGS_CLOSE_X" "$SETTINGS_CLOSE_Y" click 1 2>/dev/null || true
sleep 1

# The command palette, opened with the mouse: the keyboard does not reach
# the app under Xvfb, and a palette that only the keyboard can open is a
# palette a mouse user never finds.
echo "    the palette button is at ${PALETTE_X},${PALETTE_Y}"
xdotool mousemove "$PALETTE_X" "$PALETTE_Y" click 1 2>/dev/null || true
sleep 2
shot 06-palette

if cmp -s "$OUT_DIR/01-library.png" "$OUT_DIR/04-settings.png"; then
  echo "the settings dialog did not open -- the click on the gear missed" >&2
  exit 1
fi

say "The app is up"
echo "screenshots: $OUT_DIR"
