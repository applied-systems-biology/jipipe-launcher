#!/bin/bash
set -e

APP_NAME="JIPipe Launcher"
BUNDLE_DIR="${APP_NAME}.app"

rm -rf "$BUNDLE_DIR"
mkdir -p "$BUNDLE_DIR/Contents/MacOS"
mkdir -p "$BUNDLE_DIR/Contents/Resources"

cp jipipe-launcher-macos "$BUNDLE_DIR/Contents/MacOS/jipipe-launcher"
chmod +x "$BUNDLE_DIR/Contents/MacOS/jipipe-launcher"

# Create mode helper scripts
cat > "$BUNDLE_DIR/Contents/MacOS/JIPipe Snapshot" << 'EOF'
#!/bin/bash
DIR="$(dirname "$0")"
exec "$DIR/jipipe-launcher" --mode jipipe "$@"
EOF
chmod +x "$BUNDLE_DIR/Contents/MacOS/JIPipe Snapshot"

cat > "$BUNDLE_DIR/Contents/MacOS/ImageJ (JIPipe Snapshot)" << 'EOF'
#!/bin/bash
DIR="$(dirname "$0")"
exec "$DIR/jipipe-launcher" --mode imagej "$@"
EOF
chmod +x "$BUNDLE_DIR/Contents/MacOS/ImageJ (JIPipe Snapshot)"

cat > "$BUNDLE_DIR/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>jipipe-launcher</string>
    <key>CFBundleIdentifier</key>
    <string>org.hkijena.jipipe.launcher</string>
    <key>CFBundleVersion</key>
    <string>2.1.0</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

zip -r jipipe-launcher-macos.zip "$BUNDLE_DIR"
rm -rf "$BUNDLE_DIR"
