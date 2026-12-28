#!/bin/sh
# Makes the macOS desktop app, universal (arm64 and x86_64), and zips it:
#   package-macos.sh <indiemesh-gui> <out-dir> <version>
# <indiemesh-gui> is the universal window built by CMake; the node program is built here for
# both architectures and joined. The Qt libraries are copied into the bundle (LGPL: shared
# libraries, replaceable). The bundle is signed ad hoc, which Gatekeeper treats as unsigned:
# the first start is done with a right click and "Open" until a Developer ID signature and
# notarisation exist. Needs macdeployqt on the PATH.
set -eu
gui=$1
out=$2
version=$3
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

rm -rf "$out"
app="$out/IndieMesh.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

for target in aarch64-apple-darwin x86_64-apple-darwin; do
  rustup target add "$target" >/dev/null 2>&1 || true
  (cd "$root" && cargo build -p im-desktop --release --locked --target "$target")
done
lipo -create -output "$app/Contents/MacOS/indiemesh" \
  "$root/target/aarch64-apple-darwin/release/indiemesh" \
  "$root/target/x86_64-apple-darwin/release/indiemesh"
cp "$gui" "$app/Contents/MacOS/indiemesh-gui"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>IndieMesh</string>
<key>CFBundleDisplayName</key><string>IndieMesh</string>
<key>CFBundleIdentifier</key><string>com.kutlusoy.indiemesh</string>
<key>CFBundleExecutable</key><string>indiemesh-gui</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

macdeployqt "$app" -executable="$app/Contents/MacOS/indiemesh"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"
lipo -archs "$app/Contents/MacOS/indiemesh" "$app/Contents/MacOS/indiemesh-gui"

mkdir -p "$out/licenses"
cp "$root/LICENSE" "$root/VERSION" "$out/"
cp "$root/platform/desktop/qt/licenses/"* "$out/licenses/"
echo "packaged $(du -sh "$out" | cut -f1) in $out"
