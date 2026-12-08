#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu
cd "$(dirname "$0")/.."

mode="${1:-release}"
if [ "$mode" != release ] && [ "$mode" != --check ]; then
    printf 'Usage: %s [--check]\n' "$0" >&2
    exit 2
fi

version="$(cargo metadata --no-deps --locked --format-version 1 | jq -r '.packages[] | select(.name == "ditka") | .version')"
test -n "$version"
tag="v$version"
arch="$(uname -m)"
case "$arch" in arm64|x86_64) ;; *) printf 'Unsupported macOS architecture: %s\n' "$arch" >&2; exit 1 ;; esac

if [ "$mode" = release ]; then
    if [ -n "$(git status --porcelain)" ]; then
        printf 'Release requires a clean working tree.\n' >&2
        exit 1
    fi
    if [ "$(git branch --show-current)" != main ]; then
        printf 'Release from the main branch.\n' >&2
        exit 1
    fi
    : "${DITKA_SIGN_IDENTITY:?Set DITKA_SIGN_IDENTITY to a Developer ID Application identity}"
    : "${DITKA_NOTARY_PROFILE:?Set DITKA_NOTARY_PROFILE to a notarytool Keychain profile}"
    case "$DITKA_SIGN_IDENTITY" in
        'Developer ID Application:'*) ;;
        *) printf 'A Developer ID Application identity is required for public releases.\n' >&2; exit 1 ;;
    esac
    security find-identity -v -p codesigning | grep -F "\"$DITKA_SIGN_IDENTITY\"" >/dev/null || {
        printf 'Developer ID Application identity not found in the Keychain.\n' >&2
        exit 1
    }
    if [ "$(gh repo view --json nameWithOwner --jq '.nameWithOwner')" != nsillik/ditka ]; then
        printf 'Release this project from the nsillik/ditka GitHub repository.\n' >&2
        exit 1
    fi
    git fetch --tags origin main
    if [ "$(git rev-parse HEAD)" != "$(git rev-parse origin/main)" ]; then
        printf 'main must match origin/main before release.\n' >&2
        exit 1
    fi
    if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
        if [ "$(git rev-list -n 1 "$tag")" != "$(git rev-parse HEAD)" ]; then
            printf '%s points to a different commit.\n' "$tag" >&2
            exit 1
        fi
    fi
    if gh release view "$tag" --json url >/dev/null 2>&1; then
        printf '%s already has a GitHub release or draft.\n' "$tag" >&2
        exit 1
    fi
fi

if [ "$mode" = --check ]; then
    DITKA_SIGN_IDENTITY=- ./scripts/package-macos.sh
else
    ./scripts/package-macos.sh
fi
bundle="target/Ditka.app"
extension="$bundle/Contents/PlugIns/DitkaQuickLook.appex"
for item in "$bundle" "$extension"; do
    plist="$item/Contents/Info.plist"
    test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$plist")" = "$version"
    test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")" = "$version"
done
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$bundle/Contents/Info.plist")" = xyz.novelt.ditka
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$extension/Contents/Info.plist")" = xyz.novelt.ditka.quicklook
codesign --verify --deep --strict "$bundle"

if [ "$mode" = --check ]; then
    printf 'Release build check passed for %s (%s). No release was published.\n' "$tag" "$arch"
    exit 0
fi

assets="target/release-assets/$tag"
mkdir -p "$assets"
upload="$assets/notary-upload.zip"
ditto -c -k --keepParent --sequesterRsrc "$bundle" "$upload"
result="$assets/notary-result.json"
if ! xcrun notarytool submit "$upload" --keychain-profile "$DITKA_NOTARY_PROFILE" --wait --output-format json > "$result"; then
    cat "$result" >&2
    exit 1
fi
if [ "$(jq -r '.status' "$result")" != Accepted ]; then
    jq -r '.message // .status // "Notarization failed"' "$result" >&2
    id="$(jq -r '.id // empty' "$result")"
    if [ -n "$id" ]; then
        xcrun notarytool log "$id" --keychain-profile "$DITKA_NOTARY_PROFILE" >&2 || true
    fi
    exit 1
fi
xcrun stapler staple "$bundle"
xcrun stapler validate "$bundle"
codesign --verify --deep --strict "$bundle"
spctl --assess --type exec --verbose "$bundle"

filename="Ditka-$tag-macos-$arch.zip"
ditto -c -k --keepParent --sequesterRsrc "$bundle" "$assets/$filename"
(cd "$assets" && shasum -a 256 "$filename" > SHA256SUMS)

if ! git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
    git tag -a "$tag" -m "Ditka $tag"
fi
git push origin "$tag"
gh release create "$tag" "$assets/$filename" "$assets/SHA256SUMS" \
    --repo nsillik/ditka --verify-tag --title "Ditka $tag" --generate-notes
