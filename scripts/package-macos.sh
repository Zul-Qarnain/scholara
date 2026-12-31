#!/usr/bin/env bash
# Package Scholara as a macOS application bundle + CLI folder, zipped.
#
# Usage:
#   scripts/package-macos.sh <target> [output-dir]
#
#   target       aarch64-apple-darwin (Apple Silicon) or x86_64-apple-darwin (Intel)
#   output-dir   defaults to <repo>/dist
#
# Needs: cargo, macOS SDK (sips, iconutil, codesign, ditto), and
# libpdfium.dylib in $SCHOLARA_PDFIUM_LIB (or ~/pdfium/lib).
#
# The bundle is ad-hoc signed ("-"), not Developer ID signed or notarized:
# Gatekeeper will ask for a right-click → Open (or `xattr -cr Scholara.app`)
# on first launch after downloading. The layout matches the Windows/Linux
# packages:
#
#   Scholara.app/Contents/MacOS/scholara-desktop   the GPUI app
#   Scholara.app/Contents/MacOS/scholara-d         daemon (found as a sibling)
#   Scholara.app/Contents/MacOS/libpdfium.dylib    PDF engine (found as a sibling)
#   cli/{scholara,scholara-d,scholara-mcp}         command-line tools
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="${1:?usage: scripts/package-macos.sh <target> [output-dir]}"
OUT_DIR="${2:-$ROOT/dist}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
NUM_VERSION="${VERSION%%-*}"

case "$TARGET" in
  aarch64-apple-darwin) ARCH="arm64" ;;
  x86_64-apple-darwin) ARCH="x86_64" ;;
  *) echo "unsupported macOS target: $TARGET" >&2; exit 2 ;;
esac

say() { printf '\n==> %s\n' "$*"; }

# ---------------------------------------------------------------- build ----
say "Building release binaries for $TARGET"
# No --locked: the lockfile was generated on Linux/ARM, and the Intel cross
# build legitimately needs target-specific crates it does not mention yet
# (cargo refuses with --locked instead of resolving them).
cargo build --release --target "$TARGET" \
  -p scholara-ui -p scholara-cli -p scholara-mcp

# ----------------------------------------------------------------- pdfium ---
PDFIUM_DIR="${SCHOLARA_PDFIUM_LIB:-$HOME/pdfium/lib}"
PDFIUM="$PDFIUM_DIR/libpdfium.dylib"
if [ ! -f "$PDFIUM" ]; then
  echo "libpdfium.dylib not found in $PDFIUM_DIR" >&2
  echo "Set SCHOLARA_PDFIUM_LIB to the directory that holds it." >&2
  exit 1
fi
# A cross build (Intel on an Apple Silicon runner) can easily be handed the
# wrong-arch dylib; that only fails at dyld time on the user's Mac, so check
# the architecture now.
if command -v lipo >/dev/null 2>&1; then
  ARCHS="$(lipo -info "$PDFIUM" 2>/dev/null || true)"
  case "$ARCHS" in
    *"$ARCH"*) ;;
    *) echo "libpdfium.dylib is not $ARCH ($ARCHS); fetch the $TARGET build" >&2; exit 1 ;;
  esac
fi

# ----------------------------------------------------------------- bundle ---
NAME="Scholara-$VERSION-macos-$ARCH"
PKG="$OUT_DIR/$NAME"
APP="$PKG/Scholara.app"
say "Assembling $APP"
rm -rf "$PKG"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$PKG/cli"

BIN="$ROOT/target/$TARGET/release"
cp "$BIN/scholara-desktop" "$APP/Contents/MacOS/"
cp "$BIN/scholara-d" "$APP/Contents/MacOS/"
cp "$PDFIUM" "$APP/Contents/MacOS/libpdfium.dylib"
chmod +x "$APP/Contents/MacOS/scholara-desktop" "$APP/Contents/MacOS/scholara-d"

cp "$BIN/scholara" "$BIN/scholara-d" "$BIN/scholara-mcp" "$PKG/cli/"
chmod +x "$PKG/cli/scholara" "$PKG/cli/scholara-d" "$PKG/cli/scholara-mcp"

# ------------------------------------------------------------------- icon ---
ICON_SRC="$ROOT/assets/scholara-logo-transparent.png"
if [ -f "$ICON_SRC" ] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET="$(mktemp -d)/Icon.iconset"
  mkdir -p "$ICONSET"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$ICON_SRC" \
      --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/scholara.icns"
  rm -rf "$(dirname "$ICONSET")"
else
  # No icon lying around is not fatal: the bundle just uses the generic icon.
  if [ -f "$ICON_SRC" ]; then
    cp "$ICON_SRC" "$APP/Contents/Resources/scholara.png"
  fi
fi

# -------------------------------------------------------------- Info.plist ---
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Scholara</string>
  <key>CFBundleExecutable</key>
  <string>scholara-desktop</string>
  <key>CFBundleIconFile</key>
  <string>scholara.icns</string>
  <key>CFBundleIdentifier</key>
  <string>org.scholara.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Scholara</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$NUM_VERSION</string>
  <key>CFBundleVersion</key>
  <string>$NUM_VERSION</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
EOF

# Ad-hoc signature: enough for the local machine to trust the bundle's
# structure (Gatekeeper still asks for right-click → Open when quarantined).
if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP"
fi

# ---------------------------------------------------------------- docs -----
for f in README.md LICENSE NOTICE CHANGELOG.md; do
  [ -f "$ROOT/$f" ] && cp "$ROOT/$f" "$PKG/"
done

# ---------------------------------------------------------------- archive --
ZIP="$OUT_DIR/$NAME.zip"
say "Building $ZIP"
rm -f "$ZIP"
if command -v ditto >/dev/null 2>&1; then
  (cd "$OUT_DIR" && ditto -c -k --sequesterRsrc --keepParent "$NAME" "$NAME.zip")
else
  (cd "$OUT_DIR" && zip -qry "$NAME.zip" "$NAME")
fi

say "Done"
ls -lh "$ZIP"
echo
echo "Install it by dragging Scholara.app to /Applications."
echo "First launch after downloading: right-click Scholara.app → Open, or run:"
echo "  xattr -cr /Applications/Scholara.app"
