#!/bin/bash
# Builds one channel's AppImage (work item #5). Usage:
#   ./build-appimage.sh stable   -> jipipe-launcher-stable-linux-x64.AppImage
#   ./build-appimage.sh volvox   -> jipipe-volvox-launcher-linux-x64.AppImage
set -e

CHANNEL="${1:?usage: build-appimage.sh <stable|volvox>}"

if [ "$CHANNEL" = "stable" ]; then
    # The stable product: its own binary, desktop file and icon.
    BINARY="jipipe-launcher-stable-linux-x64"
    DESKTOP="jipipe-launcher-stable.desktop"
    ICON="jipipe-launcher-stable.png"
    OUT="jipipe-launcher-stable-linux-x64.AppImage"
elif [ "$CHANNEL" = "volvox" ]; then
    # The volvox (rolling) product.
    BINARY="jipipe-volvox-launcher-linux-x64"
    DESKTOP="jipipe-volvox-launcher.desktop"
    ICON="jipipe-volvox-launcher.png"
    OUT="jipipe-volvox-launcher-linux-x64.AppImage"
else
    echo "Unknown channel: $CHANNEL (expected stable or volvox)" >&2
    exit 1
fi

# The name the binary carries inside the AppImage (referenced by the
# AppRun and the desktop file's Exec=).
INNER="${BINARY%-linux-x64}"

APPDIR="jipipe-launcher.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin"
mkdir -p "$APPDIR/usr/share/applications"

cp "$BINARY" "$APPDIR/usr/bin/$INNER"
chmod +x "$APPDIR/usr/bin/$INNER"

# The AppRun execs THIS channel's binary (a static script cannot know
# the channel, so it is generated here).
cat > "$APPDIR/AppRun" << EOF
#!/bin/bash
HERE="\$(dirname "\$(readlink -f "\$0")")"
exec "\$HERE/usr/bin/$INNER" "\$@"
EOF
chmod +x "$APPDIR/AppRun"

cp "packaging/appimage/$DESKTOP" "$APPDIR/jipipe-launcher.desktop"

mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
cp "packaging/appimage/$ICON" "$APPDIR/usr/share/icons/hicolor/256x256/apps/$ICON"
# The desktop file's Icon=$ICON resolves against the AppDir root too.
cp "packaging/appimage/$ICON" "$APPDIR/$ICON"

# appimagetool is baked into the CI base image; the download below is the
# fallback for local runs outside CI.
if command -v appimagetool >/dev/null 2>&1; then
    APPIMAGETOOL=appimagetool
else
    if [ ! -f appimagetool ]; then
        echo "Downloading appimagetool ..."
        curl -L --fail -o appimagetool "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
        chmod +x appimagetool
    fi
    APPIMAGETOOL=./appimagetool
fi

# In Docker containers /dev/fuse is often unavailable.
# Extract-and-run mode avoids needing FUSE.
export APPIMAGE_EXTRACT_AND_RUN=1
export ARCH=x86_64

"$APPIMAGETOOL" "$APPDIR" "$OUT"

rm -rf "$APPDIR"
