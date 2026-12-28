#!/bin/bash
# Builds dist/TwinGit.app, for this Mac or for the target given:
#   build_app.sh [aarch64-apple-darwin|x86_64-apple-darwin]
# Our client IDs come from .env, which is never in
# the repository; without it the app signs in with a token.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -f .env ]; then set -a; . ./.env; set +a; fi
# The names of folders on the Mac that builds it stay out of the program.
s=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${s}--remap-path-prefix=$PWD=/twingit"
if [ $# -gt 0 ]; then
  cargo build --release --target "$1"
  bin=target/$1/release/twingit
else
  cargo build --release
  bin=target/release/twingit
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=dist/TwinGit.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$app/Contents/Library/LaunchAgents" dist/icon.iconset
cp "$bin" "$app/Contents/MacOS/TwinGit"
cp Resources/dev.sachinsharma.twingit.daily.plist "$app/Contents/Library/LaunchAgents/"
for s in 16 32 128 256 512; do
  sips -z $s $s Resources/icon.png --out "dist/icon.iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) Resources/icon.png --out "dist/icon.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns dist/icon.iconset -o "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>TwinGit</string>
<key>CFBundleIdentifier</key><string>dev.sachinsharma.twingit</string>
<key>CFBundleName</key><string>TwinGit</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
<key>NSHumanReadableCopyright</key><string>© 2026 Sachin Sharma, sachinsharma.dev. Apache License 2.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSCameraUsageDescription</key><string>To read the backup key that your phone shows. Nothing is recorded.</string>
</dict></plist>
PLIST
bash scripts/sign.sh "$app"
echo "$app $version"
