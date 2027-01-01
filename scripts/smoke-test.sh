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
ATTENTION_ID="$("$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Attention Is All You Need" --kind preprint --year 2017 \
  --doi 10.48550/arXiv.1706.03762 \
  --author "Vaswani, Ashish" --author "Shazeer, Noam" \
  --author "Parmar, Niki" --author "Uszkoreit, Jakob" --tag ml --tag vision | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')"
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Attention Is All You Need" --kind preprint --year 2017 \
  --doi 10.48550/arXiv.1706.03762 \
  --author "Vaswani, Ashish" --author "Shazeer, Noam" \
  --author "Parmar, Niki" --author "Uszkoreit, Jakob" >/dev/null
RESNET_ID="$("$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "Deep Residual Learning for Image Recognition" --kind journal_article --year 2016 \
  --doi 10.1109/CVPR.2016.90 --container "CVPR" --pages "770-778" \
  --author "He, Kaiming" --author "Zhang, Xiangyu" \
  --author "Ren, Shaoqing" --author "Sun, Jian" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')"
"$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "The Structure of Scientific Revolutions" --kind book --year 1962 \
  --publisher "University of Chicago Press" --isbn 9780226458120 \
  --author "Kuhn, Thomas S." >/dev/null
ML_COLLECTION_ID="$("$ROOT/target/release/scholara" --db "$LIB" --standalone collection \
  create "Machine Learning" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')"
# A subcollection, so the sidebar tree (indent + chevron + rollup count)
# and the multi-tag All/Any toggle are visible in the captures.
"$ROOT/target/release/scholara" --db "$LIB" --standalone collection \
  create "Transformers" --parent "$ML_COLLECTION_ID" >/dev/null
# Phase 3 surfaces: coloured tag, reading queue, related link, feed.
"$ROOT/target/release/scholara" --db "$LIB" --standalone tag color ml "#38bdf8" >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone status "$ATTENTION_ID" reading --priority 3 >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone status "$RESNET_ID" unread --priority 2 >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone related "$ATTENTION_ID" --link "$RESNET_ID" >/dev/null
"$ROOT/target/release/scholara" --db "$LIB" --standalone feed add "Example Feed" "https://example.org/feed.xml" >/dev/null
# A tiny two-page text PDF with an outline, so full-text indexing and
# the reader screenshot (page jump, find, outline) have real content.
python3 - "$WORK/example.pdf" <<'PYEOF'
import sys
nl = chr(10).encode()
def page_stream(text):
    stream = f"BT /F1 18 Tf 72 720 Td ({text}) Tj ET".encode()
    return b"<< /Length " + str(len(stream)).encode() + b" >>" + nl + b"stream" + nl + stream + nl + b"endstream"
objects = [
    b"<< /Type /Catalog /Pages 2 0 R /Outlines 8 0 R /PageMode /UseOutlines >>",
    b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    page_stream("Attention mechanisms let a model focus on relevant tokens."),
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 7 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    page_stream("Scaled dot-product attention divides by the square root."),
    b"<< /Type /Outlines /First 9 0 R /Last 10 0 R /Count 2 >>",
    b"<< /Title (Introduction) /Parent 8 0 R /Next 10 0 R /Dest [3 0 R /XYZ 0 792 0] >>",
    b"<< /Title (Methods) /Parent 8 0 R /Prev 9 0 R /Dest [6 0 R /XYZ 0 792 0] >>",
]
out = bytearray(b"%PDF-1.4" + nl)
offsets = []
for i, obj in enumerate(objects, 1):
    offsets.append(len(out))
    out += f"{i} 0 obj".encode() + nl + obj + nl + b"endobj" + nl
xref = len(out)
out += f"xref".encode() + nl + f"0 {len(objects)+1}".encode() + nl + b"0000000000 65535 f " + nl
for offset in offsets:
    out += f"{offset:010d} 00000 n ".encode() + nl
out += b"trailer" + nl + f"<< /Size {len(objects)+1} /Root 1 0 R >>".encode() + nl
out += b"startxref" + nl + str(xref).encode() + nl + b"%%EOF" + nl
open(sys.argv[1], "wb").write(out)
PYEOF
"$ROOT/target/release/scholara" --db "$LIB" --standalone attach "$ATTENTION_ID" "$WORK/example.pdf" >/dev/null || true
"$ROOT/target/release/scholara" --db "$LIB" --standalone index >/dev/null || true
# A saved search with a live count in the sidebar.
"$ROOT/target/release/scholara" --db "$LIB" --standalone saved-search create \
  "Recent ML" --condition tag:is:ml --condition year:greater_than:2015 >/dev/null
# One paper in the trash, so the Trash view shows a real card with its
# Restore / Delete permanently actions instead of the empty state. The
# add reply is compact JSON; the id is its first field.
TRASHED_ID="$("$ROOT/target/release/scholara" --db "$LIB" --standalone add \
  "A Trashed Paper About Widgets" --kind preprint --year 2020 \
  --author "Doe, Jane" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')"
"$ROOT/target/release/scholara" --db "$LIB" --standalone delete "$TRASHED_ID" >/dev/null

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

# A custom theme, imported and applied through the CLI into the same
# settings.json the desktop reads, so the Settings capture shows the
# custom-theme section with a real stored theme.
cat >"$WORK/example-theme.json" <<'JSON'
{"name":"Smoke Violet","is_dark":true,"colors":{"app_bg":"#120A1C","panel_bg":"#1B1030","bar_bg":"#160C26","card_bg":"#21143C","card_active_bg":"#2C1B4F","border":"#3D2A66","text":"#F1E9FF","text_muted":"#C4B2E8","text_faint":"#8F7BB8","accent":"#B388FF","tag_bg":"#2C1B4F","tag_text":"#D9C6FF","button_bg":"#2C1B4F","button_hover_bg":"#3D2A66","code_bg":"#0D0618","logo_stroke":"#B388FF","logo_badge_bg":"#2C1B4F","on_accent":"#160C26"}}
JSON
"$ROOT/target/release/scholara" --standalone theme import "$WORK/example-theme.json" >/dev/null
"$ROOT/target/release/scholara" --standalone theme apply "Smoke Violet" >/dev/null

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

# The Trash row in the sidebar's Library section. Derived from app.rs:
# the 56 px top bar (no status line yet), the sidebar's 12 px padding,
# the "LIBRARY" label (8 px margin, ~14 px line, 4 px margin, 2 px gap),
# then 30 px scope rows with 2 px gaps — All Papers, Favorites, Unfiled,
# Trash. The Trash row's centre is therefore about 56 + 40 + 3*32 + 15
# = 207 px below the window top, and the sidebar is 248 px wide.
TRASH_X=$((X + 124))
TRASH_Y=$((Y + 207))
echo "    the Trash row is at ${TRASH_X},${TRASH_Y}"
xdotool mousemove "$TRASH_X" "$TRASH_Y" click 1 2>/dev/null || true
sleep 2
shot 03-trash

# Reading Queue is two scope rows below Trash (Queue, then Retracted is
# after it; Queue centre = Trash centre + one 32 px row step).
QUEUE_Y=$((TRASH_Y + 32))
echo "    the Reading Queue row is at ${TRASH_X},${QUEUE_Y}"
xdotool mousemove "$TRASH_X" "$QUEUE_Y" click 1 2>/dev/null || true
sleep 2
shot 10-reading-queue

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

# The settings panel is SETTINGS_PANEL_W x SETTINGS_PANEL_H (520x740, in
# crates/scholara-ui/src/app.rs), centred in the workspace below the 56 px
# top bar with 24 px of dialog padding around it. At the default 1440x900
# window its top-left corner is therefore (460, 108). The old constants
# here (560x492) put the Parchment click 33 px too low, on the Ink row.
TOP_BAR_H=56
DIALOG_PAD=24
PANEL_W=520
PANEL_H=740
PANEL_LEFT=$((X + (WIDTH - PANEL_W) / 2))
PANEL_TOP=$((Y + TOP_BAR_H + DIALOG_PAD + (HEIGHT - TOP_BAR_H - 2 * DIALOG_PAD - PANEL_H) / 2))
# The Parchment row's centre is 186 px below the panel top: 20 px panel
# padding + 44 px header + 10 px gap + ~17 px "APPEARANCE" label + 10 px
# gap + the 53 px Midnight row + 6 px gap + half the 53 px Parchment row.
# Clicking the row's horizontal centre selects the theme just as the
# "Use" label at its right edge does.
PARCHMENT_X=$((PANEL_LEFT + PANEL_W / 2))
PARCHMENT_Y=$((PANEL_TOP + 186))

# The Zotero import dialog.
xdotool mousemove "$IMPORT_X" "$IMPORT_Y" click 1 2>/dev/null || true
sleep 2
shot 04-import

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
shot 05-settings

# The light scheme, to prove the picker really repaints the app.
echo "    the Parchment row is at ${PARCHMENT_X},${PARCHMENT_Y}"
xdotool mousemove "$PARCHMENT_X" "$PARCHMENT_Y" click 1 2>/dev/null || true
sleep 2
shot 06-parchment

# Scroll the settings panel down to the custom-theme editor entry and
# the backup section, and capture them.
xdotool mousemove "$PARCHMENT_X" $((PANEL_TOP + 370)) 2>/dev/null || true
for _ in 1 2 3 4 5 6; do xdotool click 5 2>/dev/null || true; sleep 0.3; done
sleep 1
shot 12-settings-custom-theme-backup

# The settings dialog is closed again, so the command palette can open.
# "Close" is the rightmost button in the panel's fixed footer: its centre
# is 49 px from the panel's right edge (20 px panel padding + half the
# 55 px button) and 36 px above the panel's bottom edge (20 px padding +
# half the 32 px button). Picking Parchment first adds a 24 px status
# line under the top bar ("Theme: Parchment"), which shrinks the
# workspace and moves the centred panel 12 px down, so the click is
# derived from the shifted panel top. The old fixed (905, 698) landed on
# the "Check for updates" toggle instead of closing the dialog.
SETTINGS_CLOSE_X=$((PANEL_LEFT + PANEL_W - 49))
SETTINGS_CLOSE_Y=$((PANEL_TOP + 12 + PANEL_H - 36))
echo "    the settings dialog closes at ${SETTINGS_CLOSE_X},${SETTINGS_CLOSE_Y}"
xdotool mousemove "$SETTINGS_CLOSE_X" "$SETTINGS_CLOSE_Y" click 1 2>/dev/null || true
sleep 1

# The command palette, opened with the mouse: the keyboard does not reach
# the app under Xvfb, and a palette that only the keyboard can open is a
# palette a mouse user never finds.
echo "    the palette button is at ${PALETTE_X},${PALETTE_Y}"
xdotool mousemove "$PALETTE_X" "$PALETTE_Y" click 1 2>/dev/null || true
sleep 2
shot 07-palette

# The add-by-identifier (magic wand) dialog. The top bar stays above the
# palette, and "+ Add" sits left of Import: measured widths are gear 32,
# Sync 50, Import 64, "+ Add" 62, gaps 8, right padding 16, so the
# "+ Add" centre is about WIDTH-217.
ADD_X=$((X + WIDTH - 217))
ADD_Y=$((Y + 28))
echo "    the + Add button is at ${ADD_X},${ADD_Y}"
xdotool mousemove "$ADD_X" "$ADD_Y" click 1 2>/dev/null || true
sleep 2
shot 08-add-identifier

# Type an identifier into the focused field, if the keyboard reaches the
# app under Xvfb (it does not always; the shot is honest either way).
xdotool type --delay 30 "10.48550/arXiv.1706.03762" 2>/dev/null || true
sleep 1
shot 09-add-identifier-typed

if cmp -s "$OUT_DIR/07-palette.png" "$OUT_DIR/08-add-identifier.png"; then
  echo "the add dialog did not open -- the click on + Add missed" >&2
  exit 1
fi

if cmp -s "$OUT_DIR/01-library.png" "$OUT_DIR/05-settings.png"; then
  echo "the settings dialog did not open -- the click on the gear missed" >&2
  exit 1
fi

# The PDF reader (#22): relaunch straight into the seeded attachment
# with --pdf, so the capture shows the page, page-jump/find row,
# highlight colours and the selectable page text. PDFium must be
# findable (SCHOLARA_PDFIUM_LIB or LD_LIBRARY_PATH) or the pane shows
# its honest backend-unavailable error instead of the page.
say "The PDF reader"
kill "$APP_PID" 2>/dev/null || true
sleep 1
"$ROOT/target/release/scholara-desktop" --db "$LIB" --pdf "$WORK/example.pdf" >"$WORK/app-reader.log" 2>&1 &
APP_PID=$!
WID=""
for _ in $(seq 1 60); do
  WID="$(xdotool search --onlyvisible --name Scholara 2>/dev/null | head -1 || true)"
  [ -n "$WID" ] && break
  sleep 1
done
if [ -z "$WID" ]; then
  echo "the reader window did not open" >&2
  tail -40 "$WORK/app-reader.log" >&2 || true
  exit 1
fi
eval "$(xdotool getwindowgeometry --shell "$WID" 2>/dev/null || echo 'X=0 Y=0 WIDTH=1440 HEIGHT=900')"
xdotool mousemove $((X + 60)) $((Y + 400)) 2>/dev/null || true
xdotool windowfocus --sync "$WID" 2>/dev/null || true
sleep 4
shot 11-reader
if cmp -s "$OUT_DIR/01-library.png" "$OUT_DIR/11-reader.png"; then
  echo "the reader view did not appear -- 11-reader matches the library" >&2
  exit 1
fi

say "The app is up"
echo "screenshots: $OUT_DIR"
