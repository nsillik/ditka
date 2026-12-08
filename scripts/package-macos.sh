#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
cargo build --release --locked -p ditka-quicklook-renderer
version="$(cargo metadata --no-deps --locked --format-version 1 | jq -r '.packages[] | select(.name == "ditka") | .version')"
test -n "$version"
bundle="target/Ditka.app/Contents"
mkdir -p "$bundle/MacOS"
mkdir -p "$bundle/Resources"
cp target/release/ditka "$bundle/MacOS/ditka"
xcrun actool --compile "$bundle/Resources" \
    --platform macosx --minimum-deployment-target 13.0 \
    --app-icon Ditka --output-partial-info-plist "$bundle/icon-info.plist" \
    --output-format human-readable-text assets/Ditka.icon
rm "$bundle/icon-info.plist"
test -f "$bundle/Resources/Assets.car"
test -f "$bundle/Resources/Ditka.icns"
cp assets/Info.plist "$bundle/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" "$bundle/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$bundle/Info.plist"
extension="$bundle/PlugIns/DitkaQuickLook.appex"
mkdir -p "$extension/Contents/MacOS"
cp macos/quicklook/Info.plist "$extension/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" "$extension/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$extension/Contents/Info.plist"
xcrun swiftc -O -whole-module-optimization -parse-as-library -emit-executable \
    -application-extension -module-name DitkaQuickLook \
    -target "$(uname -m)-apple-macosx13.0" \
    -sdk "$(xcrun --sdk macosx --show-sdk-path)" \
    -import-objc-header macos/quicklook/Renderer.h \
    macos/quicklook/PreviewProvider.swift \
    -L target/release -lditka_quicklook_renderer \
    -framework QuickLookUI -framework AppKit -liconv \
    -Xlinker -dead_strip -Xlinker -e -Xlinker _NSExtensionMain \
    -o "$extension/Contents/MacOS/DitkaQuickLook"
identity="${DITKA_SIGN_IDENTITY:--}"
if [ "$identity" = - ]; then
    codesign --force --sign - --timestamp=none \
        --entitlements macos/quicklook/Entitlements.plist "$extension"
    codesign --force --sign - --timestamp=none "${bundle%/Contents}"
else
    codesign --force --options runtime --timestamp --sign "$identity" \
        --entitlements macos/quicklook/Entitlements.plist "$extension"
    codesign --force --options runtime --timestamp --sign "$identity" "${bundle%/Contents}"
fi
codesign --verify --deep --strict "${bundle%/Contents}"
printf 'Built %s/target/Ditka.app\n' "$PWD"
