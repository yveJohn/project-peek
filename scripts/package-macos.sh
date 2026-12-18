#!/bin/bash
# Build a self-contained, ad-hoc signed Apple Silicon preview for local testing.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]]; then
    echo "This package targets macOS on Apple Silicon." >&2
    exit 1
fi
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="$PWD/target"
cargo build --workspace --release --locked
version=$(awk -F'"' '/^version = "/ { print $2; exit }' Cargo.toml)
test -n "$version"
out="$PWD/dist"
mkdir -p "$out"
work=$(mktemp -d "$out/.macos-XXXXXX")
trap 'rm -rf -- "$work"' EXIT
app_name="项目一览"
app="$work/disk/$app_name.app"
bin="$app/Contents/MacOS"
assets="$app/Contents/Resources"
mkdir -p "$bin" "$assets"
for name in desktop daemon mcp; do
    file="project-peek-$name"
    install -m 755 "target/release/$file" "$bin/$file"
    lipo "$bin/$file" -verify_arch arm64
    if [[ "$name" != desktop ]]; then
        codesign --force --sign - --identifier "app.projectpeek.$name" "$bin/$file"
    fi
done
swift -module-cache-path "$PWD/target/icon-cache" packaging/render-icon.swift \
    packaging/ProjectPeek.svg "$work/ProjectPeek.iconset"
iconutil --convert icns "$work/ProjectPeek.iconset" --output "$assets/ProjectPeek.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>project-peek-desktop</string>
  <key>CFBundleName</key><string>$app_name</string>
  <key>CFBundleDisplayName</key><string>$app_name</string>
  <key>CFBundleIdentifier</key><string>app.projectpeek.desktop</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleIconFile</key><string>ProjectPeek.icns</string>
  <key>CFBundleDevelopmentRegion</key><string>zh_CN</string>
  <key>CFBundleLocalizations</key><array><string>zh_CN</string><string>en</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
ln -s /Applications "$work/disk/Applications"
dmg="Project-Peek-$version-macOS-arm64.dmg"
hdiutil create -quiet -volname "$app_name" -srcfolder "$work/disk" -format UDZO "$work/$dmg"
hdiutil verify -quiet "$work/$dmg"
previous="$out/$app_name.app"
if [[ -e "$previous" ]]; then
    # Only replace this script's own previous bundle, never an unrelated folder.
    [[ ! -L "$previous" && "$(plutil -extract CFBundleIdentifier raw "$previous/Contents/Info.plist")" = app.projectpeek.desktop ]]
    mv "$previous" "$work/previous.app"
fi
mv "$app" "$previous"
mv "$work/$dmg" "$out/$dmg"
(cd "$out" && shasum -a 256 "$dmg" > "$dmg.sha256" && cat "$dmg.sha256")
printf '%s\n' "$previous" "$out/$dmg"
