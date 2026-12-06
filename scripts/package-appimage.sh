#!/usr/bin/env bash
# Package Scholara as a Linux AppImage.
#
# The image bundles everything the app needs at run time:
#
#   scholara-desktop   the GPUI application
#   scholara-d         the single-writer daemon it talks to
#   libpdfium.so       the PDF engine the native reader links against
#   libxkbcommon*      the keyboard libraries, which are the ones a minimal
#                      distro is most likely to be missing
#
# Everything else (libX11, Mesa, fontconfig, freetype) is expected from the
# host: those are part of any desktop Linux, and bundling a second copy of
# the X11 or GL stack tends to break more than it fixes.
#
# Usage:
#   scripts/package-appimage.sh [output-dir]
#
# Needs: cargo, mksquashfs (squashfs-tools) and appimagetool.
# PDFium is looked up in $SCHOLARA_PDFIUM_LIB, then ~/.pdfium/lib.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT/dist}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
ARCH="$(uname -m)"
APPDIR="$OUT_DIR/Scholara.AppDir"
IMAGE="$OUT_DIR/Scholara-$VERSION-$ARCH.AppImage"

say() { printf '\n==> %s\n' "$*"; }

# ---------------------------------------------------------------- build ----
say "Building release binaries"
cargo build --release -p scholara-ui --bin scholara-desktop
cargo build --release -p scholara-cli --bin scholara-d

# ----------------------------------------------------------------- pdfium ---
PDFIUM_DIR="${SCHOLARA_PDFIUM_LIB:-$HOME/pdfium/lib}"
PDFIUM="$PDFIUM_DIR/libpdfium.so"
if [ ! -f "$PDFIUM" ]; then
  echo "libpdfium.so not found in $PDFIUM_DIR" >&2
  echo "Set SCHOLARA_PDFIUM_LIB to the directory that holds it." >&2
  exit 1
fi

# ----------------------------------------------------------------- appdir ---
say "Assembling $APPDIR"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" "$APPDIR/usr/share/icons/hicolor/512x512/apps"

cp "$ROOT/target/release/scholara-desktop" "$APPDIR/usr/bin/"
cp "$ROOT/target/release/scholara-d" "$APPDIR/usr/bin/"
cp "$PDFIUM" "$APPDIR/usr/lib/libpdfium.so"

# The keyboard stack: present on every desktop distro, but missing often
# enough on server and container images that it is worth carrying.
for lib in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
  found="$(ldconfig -p 2>/dev/null | awk -v n="$lib" '$1==n && /x86-64/ {print $NF; exit}')"
  [ -n "$found" ] && cp -L "$found" "$APPDIR/usr/lib/$lib" || true
done

# ------------------------------------------------------------------- icon ---
ICON_SRC="$ROOT/assets/scholara-logo-transparent.png"
if command -v convert >/dev/null 2>&1 && [ -f "$ICON_SRC" ]; then
  convert "$ICON_SRC" -resize 512x512 "$APPDIR/usr/share/icons/hicolor/512x512/apps/scholara.png"
else
  cp "$ICON_SRC" "$APPDIR/usr/share/icons/hicolor/512x512/apps/scholara.png"
fi
cp "$APPDIR/usr/share/icons/hicolor/512x512/apps/scholara.png" "$APPDIR/scholara.png"
cp "$APPDIR/usr/share/icons/hicolor/512x512/apps/scholara.png" "$APPDIR/.DirIcon"

# --------------------------------------------------------------- desktop ----
cat > "$APPDIR/scholara.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Scholara
Comment=Ultra-lightweight, local-first reference manager
Exec=AppRun %U
Icon=scholara
Categories=Office;Education;Science;
Keywords=library;reference;papers;bibliography;zotero;pdf;research;
Terminal=false
StartupNotify=true
StartupWMClass=Scholara
X-AppImage-Name=Scholara
X-AppImage-Version=$VERSION
EOF

# ---------------------------------------------------------------- apprun ---
# The launcher copies the daemon and the PDF engine out of the (temporary)
# FUSE mount into the user's data directory. Without that, the daemon would
# keep the mount alive for as long as it runs and pin /tmp/.mount_* open.
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
set -e
HERE="$(dirname "$(readlink -f "$0")")"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/scholara"

mkdir -p "$DATA/bin" "$DATA/lib"

# Copy only when the copy is missing or older than the one in the image.
copy_if_stale() {
  src="$1"; dst="$2"
  [ -f "$src" ] || return 0
  if [ ! -f "$dst" ] || [ "$src" -nt "$dst" ]; then
    cp -f "$src" "$dst"
  fi
}

copy_if_stale "$HERE/usr/bin/scholara-d" "$DATA/bin/scholara-d"
copy_if_stale "$HERE/usr/lib/libpdfium.so" "$DATA/lib/libpdfium.so"
chmod +x "$DATA/bin/scholara-d" 2>/dev/null || true

LD_LIBRARY_PATH="$DATA/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export LD_LIBRARY_PATH
SCHOLARA_DAEMON="$DATA/bin/scholara-d"
export SCHOLARA_DAEMON
SCHOLARA_DB="${SCHOLARA_DB:-$DATA/library.sqlite}"
export SCHOLARA_DB
mkdir -p "$(dirname "$SCHOLARA_DB")"

exec "$HERE/usr/bin/scholara-desktop" "$@"
EOF
chmod +x "$APPDIR/AppRun"

# ------------------------------------------------------------- appimage -----
say "Building $IMAGE"
rm -f "$IMAGE"
if command -v appimagetool >/dev/null 2>&1; then
  appimagetool "$APPDIR" "$IMAGE"
else
  # Fall back to the runtime + mksquashfs route when appimagetool is not
  # installed. The type-2 runtime finds its filesystem by the squashfs
  # magic at the end of the file, so a plain concatenation is enough.
  RUNTIME="${APPIMAGE_RUNTIME:-}"
  if [ -z "$RUNTIME" ]; then
    echo "appimagetool not found. Install it, or set APPIMAGE_RUNTIME to a" >&2
    echo "type-2 runtime file (e.g. runtime-x86_64 from AppImageKit)." >&2
    exit 1
  fi
  cat "$RUNTIME" > "$IMAGE"
  mksquashfs "$APPDIR" "$IMAGE.squashfs" -root-owned -noappend -no-progress -comp gzip
  cat "$IMAGE.squashfs" >> "$IMAGE"
  rm -f "$IMAGE.squashfs"
  chmod +x "$IMAGE"
fi

say "Done"
ls -lh "$IMAGE"
echo
echo "Install it with:"
echo "  chmod +x $IMAGE && sudo mv $IMAGE /opt/scholara.AppImage"
echo "  ln -s /opt/scholara.AppImage /usr/local/bin/scholara"
