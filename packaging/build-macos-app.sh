#!/bin/bash
# Builds one channel's macOS app bundle (work item #5). Usage:
#   ./build-macos-app.sh stable   -> jipipe-launcher-stable-macos.zip
#   ./build-macos-app.sh volvox   -> jipipe-volvox-launcher-macos.zip
#
# The volvox bundle keeps the LEGACY name and bundle id ("JIPipe
# Launcher.app", org.hkijena.jipipe.launcher): it is the product the
# snapshot launcher's self-update flow installs, and self-update replaces
# the bundle at its running path.
set -e

CHANNEL="${1:?usage: build-macos-app.sh <stable|volvox>}"

if [ "$CHANNEL" = "stable" ]; then
    APP_NAME="JIPipe Stable Launcher"
    BUNDLE_ID="org.hkijena.jipipe.launcher.stable"
    # The CI artifact this script consumes...
    INPUT="jipipe-launcher-stable-macos"
    # ...and the executable name INSIDE the bundle (differs from the
    # artifact name for the volvox channel).
    EXE="jipipe-launcher-stable"
    PRODUCT_LABEL="JIPipe"
    ICON="jipipe-launcher-stable.icns"
    OUT="jipipe-launcher-stable-macos.zip"
elif [ "$CHANNEL" = "volvox" ]; then
    APP_NAME="JIPipe Launcher"
    BUNDLE_ID="org.hkijena.jipipe.launcher"
    INPUT="jipipe-volvox-launcher-macos"
    EXE="jipipe-launcher"
    PRODUCT_LABEL="JIPipe Volvox"
    ICON="jipipe-volvox-launcher.icns"
    OUT="jipipe-volvox-launcher-macos.zip"
else
    echo "Unknown channel: $CHANNEL (expected stable or volvox)" >&2
    exit 1
fi

# The publish version. CI sets LAUNCHER_PUBLISH_VERSION (X.Y.IID);
# 0.0.0 is only for local manual builds.
APPVERSION="${LAUNCHER_PUBLISH_VERSION:-0.0.0}"

BUNDLE_DIR="${APP_NAME}.app"

rm -rf "$BUNDLE_DIR"
mkdir -p "$BUNDLE_DIR/Contents/MacOS"
mkdir -p "$BUNDLE_DIR/Contents/Resources"

cp "${INPUT}" "$BUNDLE_DIR/Contents/MacOS/${EXE}"
chmod +x "$BUNDLE_DIR/Contents/MacOS/${EXE}"

# The bundle icon (Finder/Dock): the channel product's mark.
cp "packaging/macos/${ICON}" "$BUNDLE_DIR/Contents/Resources/${ICON}"

# Create mode helper scripts
cat > "$BUNDLE_DIR/Contents/MacOS/${PRODUCT_LABEL}" << EOF
#!/bin/bash
DIR="\$(dirname "\$0")"
exec "\$DIR/${EXE}" --mode jipipe "\$@"
EOF
chmod +x "$BUNDLE_DIR/Contents/MacOS/${PRODUCT_LABEL}"

cat > "$BUNDLE_DIR/Contents/MacOS/ImageJ (${PRODUCT_LABEL})" << EOF
#!/bin/bash
DIR="\$(dirname "\$0")"
exec "\$DIR/${EXE}" --mode imagej "\$@"
EOF
chmod +x "$BUNDLE_DIR/Contents/MacOS/ImageJ (${PRODUCT_LABEL})"

cat > "$BUNDLE_DIR/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>${EXE}</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleVersion</key>
    <string>${APPVERSION}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleIconFile</key>
    <string>${ICON%.icns}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

zip -r "$OUT" "$BUNDLE_DIR"
rm -rf "$BUNDLE_DIR"
