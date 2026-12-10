#!/bin/bash
# Builds one channel's macOS app bundle (work item #5). Usage:
#   ./build-macos-app.sh stable   -> jipipe-stable-macos.zip
#   ./build-macos-app.sh volvox   -> jipipe-volvox-macos.zip
#
# Rename release (#12): the bundles carry the product names and ids:
# "JIPipe.app" (org.hkijena.jipipe) for stable and "JIPipe Volvox.app"
# (org.hkijena.jipipe.volvox) for volvox. The self-update flow is
# name-agnostic since the update bridge: it finds the staged bundle by glob
# (the single *.app directory in the extract dir) and installs it under that
# bundle's own name, so archives with the old names keep applying.
set -e

CHANNEL="${1:?usage: build-macos-app.sh <stable|volvox>}"

if [ "$CHANNEL" = "stable" ]; then
    APP_NAME="JIPipe"
    BUNDLE_ID="org.hkijena.jipipe"
    # The CI artifact this script consumes...
    INPUT="jipipe-launcher-stable-macos"
    # ...and the executable name INSIDE the bundle (differs from the
    # artifact name for the volvox channel).
    EXE="jipipe-launcher-stable"
    PRODUCT_LABEL="JIPipe"
    ICON="jipipe-launcher-stable.icns"
    OUT="jipipe-stable-macos.zip"
elif [ "$CHANNEL" = "volvox" ]; then
    APP_NAME="JIPipe Volvox"
    BUNDLE_ID="org.hkijena.jipipe.volvox"
    INPUT="jipipe-volvox-launcher-macos"
    EXE="jipipe-launcher"
    PRODUCT_LABEL="JIPipe Volvox"
    ICON="jipipe-volvox-launcher.icns"
    OUT="jipipe-volvox-macos.zip"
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

# Mode helper scripts. They live in Resources (not MacOS): every file in
# MacOS is sealed by codesign as nested code with a cdhash requirement, and
# script signatures ride in the resource fork, which zip-based distribution
# does not reliably preserve. As plain resources their content hash survives
# any extractor (jipipe work item #1480).
cat > "$BUNDLE_DIR/Contents/Resources/${PRODUCT_LABEL}" << EOF
#!/bin/bash
DIR="\$(dirname "\$0")"
exec "\$DIR/../MacOS/${EXE}" --mode jipipe "\$@"
EOF
chmod +x "$BUNDLE_DIR/Contents/Resources/${PRODUCT_LABEL}"

cat > "$BUNDLE_DIR/Contents/Resources/ImageJ (${PRODUCT_LABEL})" << EOF
#!/bin/bash
DIR="\$(dirname "\$0")"
exec "\$DIR/../MacOS/${EXE}" --mode imagej "\$@"
EOF
chmod +x "$BUNDLE_DIR/Contents/Resources/ImageJ (${PRODUCT_LABEL})"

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

# Ad-hoc sign the assembled bundle (jipipe work item #1480).
#
# The cargo-built executable inside carries the linker's ad-hoc signature,
# but that signature does not cover the bundle around it: the Info.plist
# stays unbound and no resource seal exists, so Gatekeeper reports the
# quarantined download as damaged ("corrupt and can't be opened") instead of
# showing the usual unidentified-developer prompt. Signing the bundle makes
# the seal valid; the verification below fails the build otherwise.
codesign --force --sign - "$BUNDLE_DIR"
codesign --verify "$BUNDLE_DIR"

zip -r "$OUT" "$BUNDLE_DIR"
rm -rf "$BUNDLE_DIR"
