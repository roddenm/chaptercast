#!/bin/bash
# Build Chaptercast and wrap it as Chaptercast.app in /Applications (or the folder given).
set -euo pipefail
cd "$(dirname "$0")"
DEST="${1:-/Applications}"
cargo build --release

# The Neural Engine helper (Swift). Optional: without it, transcription runs on the CPU.
HELPER=""
if command -v swift >/dev/null 2>&1; then
  echo "Building the Neural Engine helper (the first build fetches FluidAudio and takes a few minutes)…"
  if swift build -c release --package-path macos-helper; then
    HELPER="$(swift build -c release --package-path macos-helper --show-bin-path)/chaptercast-ane"
  else
    echo "warning: the Neural Engine helper didn't build; transcription will use the CPU." >&2
  fi
else
  echo "note: Swift isn't installed (xcode-select --install), so transcription will use the CPU." >&2
fi
APP="$DEST/Chaptercast.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/chaptercast "$APP/Contents/MacOS/chaptercast"
cp assets/chaptercast.icns "$APP/Contents/Resources/chaptercast.icns"
if [ -n "$HELPER" ] && [ -f "$HELPER" ]; then
  cp "$HELPER" "$APP/Contents/MacOS/chaptercast-ane"
  echo "Included the Neural Engine helper."
fi
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Chaptercast</string>
  <key>CFBundleDisplayName</key><string>Chaptercast</string>
  <key>CFBundleIdentifier</key><string>io.github.roddenm.chaptercast</string>
  <key>CFBundleExecutable</key><string>chaptercast</string>
  <key>CFBundleIconFile</key><string>chaptercast</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <!-- Keep transcription and encoding at full speed when the window is hidden or in the background -->
  <key>NSAppSleepDisabled</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
</dict>
</plist>
PLIST
# Ad-hoc sign so Gatekeeper treats it as a normal local build.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
touch "$APP"   # so Finder picks up the icon
echo "Installed $APP"
