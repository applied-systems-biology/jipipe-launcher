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

# Download appimagetool if not present
if [ ! -f appimagetool ]; then
    echo "Downloading appimagetool ..."
    curl -L --fail -o appimagetool "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
    chmod +x appimagetool
fi

# In Docker containers /dev/fuse is often unavailable.
# Extract-and-run mode avoids needing FUSE.
export APPIMAGE_EXTRACT_AND_RUN=1
export ARCH=x86_64

./appimagetool "$APPDIR" jipipe-launcher-linux-x64.AppImage

rm -rf "$APPDIR"
