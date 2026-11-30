#!/bin/bash
set -e

APPDIR="jipipe-launcher.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin"
mkdir -p "$APPDIR/usr/share/applications"

cp jipipe-launcher-linux-x64 "$APPDIR/usr/bin/jipipe-launcher"
chmod +x "$APPDIR/usr/bin/jipipe-launcher"

cp packaging/appimage/AppRun "$APPDIR/AppRun"
chmod +x "$APPDIR/AppRun"

cp packaging/appimage/jipipe-launcher.desktop "$APPDIR/jipipe-launcher.desktop"

mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
cp packaging/appimage/jipipe-launcher.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/jipipe-launcher.png"
cp packaging/appimage/jipipe-launcher.png "$APPDIR/jipipe-launcher.png"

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

"$APPIMAGETOOL" "$APPDIR" jipipe-launcher-linux-x64.AppImage

rm -rf "$APPDIR"
